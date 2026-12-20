"""도구 호출 교정·재호출: 계획 고쳐 묻기, 힌트 보는 폴백, 오타 교정."""

import pytest

from app.providers.llm.base import ChatTurn, LLMProvider
from app.schemas.search import SearchHit
from app.services.chat import (
    _Step,
    decide,
    rule_next,
)
from app.services.chat_tools import ANSWER
from app.services.chat.correct import (
    corrected_name,
    correction_candidates,
    correction_due,
    correction_note,
)
from app.services.chat_tools.base import ToolContext, ToolResult


@pytest.fixture(autouse=True)
def _login(client, auth_headers):
    """모든 API가 로그인 필수라 채팅 테스트는 로그인한 상태로 부른다 (test_chat.py와 같음)."""
    client.headers.update(auth_headers)


def _failed_step(action, query="타이네놀"):
    return _Step(action, query, query, "찾아보려고", False, ToolResult(""))


def _all_failed():
    return [_failed_step("search_our_drugs"), _failed_step("lookup_drug_label"), _failed_step("search_encyclopedia")]


def test_rule_next_falls_back_to_hinted_special_tool():
    # 약 정보 순서로도 못 찾았으면 힌트의 병용 확인을 태운다 (양주+타이네놀 실측)
    assert rule_next(_all_failed(), ["check_interactions"]) == "check_interactions"


def test_rule_next_answers_when_specials_used_up():
    done = _all_failed() + [_failed_step("check_interactions")]
    assert rule_next(done, ["check_interactions"]) == ANSWER


def test_rule_next_keeps_chain_order_first():
    # 약 정보 순서가 남았으면 힌트 특별 도구보다 순서가 먼저다
    done = [_failed_step("search_our_drugs")]
    assert rule_next(done, ["check_interactions"]) == "lookup_drug_label"


class _StreamLLM(LLMProvider):
    """chat_json_stream 조각을 차례로 내는 가짜 LLM. plans에는 받은 시스템을 기록한다."""

    def __init__(self, streams):
        self.streams, self.plans = list(streams), []

    def chat_json_stream(self, system, turns, schema, max_tokens=None):
        self.plans.append(system)
        yield self.streams.pop(0)

    def chat(self, system, turns):
        return "확인해 드릴게요."


def _prompts():
    from app.prompts.base import build_prompts
    from app.prompts.common import COMMON

    assert set(COMMON) >= {f for f in ("plan", "answer_head")}, "공통 프롬프트가 비었으면 테스트가 의미 없음"
    return build_prompts("test", "t", 400)


def _decide_result(gen):
    try:
        while True:
            next(gen)
    except StopIteration as e:
        return e.value
    raise AssertionError("decide가 끝나지 않음")


def _turns(text="타이레놀 뭐야?"):
    return [ChatTurn("user", text)]


def test_decide_repairs_broken_plan_once():
    # 첫 계획이 잘리면 자세한 형식 지시와 함께 한 번만 고쳐 묻고, 고쳐지면 그대로 따른다
    llm = _StreamLLM(['{"thought": "찾아보려', '{"thought": "찾아보려고", "action": "search_our_drugs", "query": "타이레놀"}'])
    action, query, thought, by_rule = _decide_result(decide(llm, _prompts(), _turns(), [], [], "타이레놀 뭐야?"))
    assert (action, query, by_rule) == ("search_our_drugs", "타이레놀", False)
    assert len(llm.plans) == 2 and "[Fix the format]" in llm.plans[1]


def test_decide_falls_back_when_repair_fails():
    # 고쳐 물어도 틀리면 규칙으로 진행한다
    llm = _StreamLLM(['{"thought": "찾아보려', "not json"])
    action, query, thought, by_rule = _decide_result(decide(llm, _prompts(), _turns(), [], [], "타이레놀 뭐야?"))
    assert action == "search_our_drugs" and by_rule and thought.startswith("(규칙) AI 응답 형식이 맞지 않아")
    assert len(llm.plans) == 2


class _TypoRetriever:
    """'타이네놀'처럼 치면 타이레놀을 돌려주는 pg_trgm 흉내. 그 밖은 빈 목록."""

    def search_by_name(self, query, kind, top_k):
        if "타이네놀" in query:
            return [
                SearchHit(
                    drug_id=1, kind="human", product_name="타이레놀정500밀리그람",
                    section_type="효능", snippet="", score=0.8, source="test",
                )
            ]
        return []


def _correction_ctx(search_text="타이네놀 뭐야?"):
    return ToolContext(
        retriever=_TypoRetriever(), web=None, label=None, client=None, my_meds=None,
        user_id="t", search_text=search_text, query_vector=[],
    )


def test_correction_finds_typo_candidate():
    ctx = _correction_ctx()
    assert correction_due(_all_failed())
    assert correction_candidates(ctx, "타이네놀 뭐야?") == [("타이네놀", "타이레놀정500밀리그람")]


def test_correction_skips_when_result_exists():
    done = [_Step("search_our_drugs", "타이레놀", "타이레놀", "찾아보려고", False, ToolResult("효능: 해열"))]
    assert not correction_due(done)


def test_correction_runs_only_once():
    done = _all_failed() + [_Step("search_our_drugs", "타이레놀정500밀리그람", "타이레놀정500밀리그람",
                                  "(규칙) 오타 교정 '타이네놀'을(를) '타이레놀정500밀리그람'으로 보고 찾아요",
                                  True, ToolResult(""))]
    assert not correction_due(done)


def test_correction_runs_with_interactions_path():
    # 병용 확인이 껴도 이름 찾기가 다 비었으면 교정한다 (이름 매칭 실패가 곧 오타 신호)
    done = _all_failed() + [_failed_step("check_interactions")]
    assert correction_due(done)


def test_correction_skips_symptom_and_records_path():
    # 증상·내 기록 경로에는 끼지 않는다
    assert not correction_due(_all_failed() + [_failed_step("find_drugs_by_symptom")])
    assert not correction_due(_all_failed() + [_failed_step("get_my_records")])


def test_correction_skips_symptom_words():
    # 증상 낱말은 오타가 아니라 교정 후보에서 뺀다 ('아프고' → 아프소겐정 오인용 방지)
    from app.services.chat.correct import _is_symptom_word
    assert _is_symptom_word("아프고")
    assert _is_symptom_word("열나는데")
    assert _is_symptom_word("졸려요")
    assert not _is_symptom_word("타이네놀")
    assert not _is_symptom_word("탁센")


def test_correction_ignores_symptom_match_despite_hits():
    # 검색에 증상 낱말이 들어간 약 이름이 걸려도 후보로 삼지 않는다
    from app.services.chat.correct import correction_candidates
    from app.schemas.search import SearchHit

    class _SymptomHitRetriever:
        def search_by_name(self, word, vector, limit=5):
            if word == "아프고":
                return [SearchHit(product_name="아프소겐정(파모티딘)", drug_id=9, kind="human",
                                  section_type="효능", snippet="", score=0.9, source="test")]
            return []

    ctx = ToolContext(
        retriever=_SymptomHitRetriever(), web=None, label=None, client=None, my_meds=None,
        user_id="t", search_text="목 아프고 열나는데 먹을 약 있어?", query_vector=[],
    )
    assert correction_candidates(ctx, "목 아프고 열나는데 먹을 약 있어?") == []


def test_correction_note_names_fixed_drug():
    # 교정한 이름으로 답한다는 한 줄 (받침 있으면 '으로', 없으면 '로')
    assert correction_note("타이레놀정500밀리그람") == "'타이레놀정500밀리그람'으로 보고 답해요."
    assert correction_note("판콜에이") == "'판콜에이'로 보고 답해요."
    assert corrected_name(_all_failed()) is None
    done = _all_failed() + [_Step("search_our_drugs", "타이레놀정500밀리그람", "타이네놀",
                                  "(규칙) 오타 교정", True, ToolResult("효능: 해열"))]
    assert corrected_name(done) == "타이레놀정500밀리그람"


def test_agent_corrects_typo_and_retries_with_fixed_name(client):
    # '해열진퉁정'(오타)으로 물으면 약 정보가 다 비고, 교정이 '해열진통정 500mg (예시)'으로 다시 찾아 답한다
    from app.dependencies import retriever_dep, web_search_dep
    from app.main import app
    from app.services.chat_tools import TOOLS
    from tests.test_chat import _PlanningLLM, _ask, _use_llm

    class _FuzzyRetriever:
        # 오타·정타가 들어간 검색어에만 pg_trgm 흉내를 낸다. 그 밖은 빈 목록.
        def search_by_name(self, query, kind, top_k):
            if "진퉁정" in query or "진통정" in query:
                return [
                    SearchHit(
                        drug_id=1, kind="human", product_name="해열진통정 500mg (예시)",
                        section_type="효능", snippet="", score=0.9, source="mock",
                    )
                ]
            return []

        def search(self, query, query_vector, kind, top_k):
            return []

    class _EmptyWeb:
        def search(self, query, max_results):
            return []

        def suggest(self, query, limit=3):
            return []

    app.dependency_overrides[retriever_dep] = lambda: _FuzzyRetriever()
    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    try:
        _use_llm(_PlanningLLM(
            ("search_our_drugs", "해열진퉁정"), ("lookup_drug_label", "해열진퉁정"),
            ("search_encyclopedia", "해열진퉁정"),
        ))
        body = _ask(client, "해열진퉁정 뭐야?")
    finally:
        app.dependency_overrides.pop(retriever_dep, None)
        app.dependency_overrides.pop(web_search_dep, None)
    assert body["tools_used"] == ["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색", "우리 약 정보 검색"]
    last = body["steps"][-1]
    assert last["by_rule"] and last["found"] and last["thought"].startswith("(규칙) 오타 교정")
    assert last["query"] == "해열진통정 500mg (예시)"
    assert body["sources"] and TOOLS["search_our_drugs"].label in body["tools_used"]
    # 교정한 이름으로 답한다는 안내가 답 맨 앞에 붙는다
    assert body["reply"].startswith("'해열진통정 500mg (예시)'으로 보고 답해요.")
