"""섀도 플래너 테스트: 일치·불일치·형식 오류·타임아웃 네 경우 모두 사용자 응답(기존 결정)이 동일함을 확인한다."""

import json
import time

from app.providers.llm.base import ChatTurn, LLMProvider
from app.services.chat.planner_shadow import decide_with_shadow, get_counts, reset_counts
from app.services.chat_tools import ANSWER


def _prompts():
    from app.prompts.base import build_prompts
    from app.prompts.common import COMMON

    assert set(COMMON) >= {f for f in ("plan", "answer_head")}, "공통 프롬프트가 비었으면 테스트가 의미 없음"
    return build_prompts("test", "t", 400)


def _turns(text="타이레놀 뭐야?"):
    return [ChatTurn("user", text)]


def _drain(gen):
    events = []
    try:
        while True:
            events.append(next(gen))
    except StopIteration as e:
        return events, e.value
    raise AssertionError("제너레이터가 끝나지 않음")


class _MainLLM(LLMProvider):
    """본 결정용: 항상 우리 약 검색을 고른다 (think 경로)."""

    def __init__(self):
        self.think_calls = 0

    def chat_json_stream(self, system, turns, schema, max_tokens=None):
        yield '{"thought": "찾아보려고", "action": "search_our_drugs", "query": "타이레놀"}'

    def chat_json_stream_think(self, system, turns, schema, max_tokens=None):
        self.think_calls += 1
        yield from self.chat_json_stream(system, turns, schema, max_tokens)

    def chat(self, system, turns):
        return "확인해 드릴게요."


class _PlannerLLM(LLMProvider):
    """섀도 플래너용: 정해진 조각을 논씽크 경로로만 낸다."""

    def __init__(self, pieces, delay=0.0):
        self.pieces = list(pieces)
        self.delay = delay
        self.calls = 0

    def chat_json_stream(self, system, turns, schema, max_tokens=None):
        self.calls += 1
        if self.delay:
            time.sleep(self.delay)
        for piece in self.pieces:
            yield piece

    def chat(self, system, turns):
        return "확인해 드릴게요."


def _run_case(planner, tmp_path, timeout=15.0):
    from app.services.chat.plan import decide

    reset_counts()
    log_path = tmp_path / "shadow.jsonl"
    main = _MainLLM()
    base_events, base_result = _drain(decide(main, _prompts(), _turns(), [], [], "타이레놀 뭐야?"))
    main2 = _MainLLM()
    shadow_events, shadow_result = _drain(
        decide_with_shadow(
            main2, _prompts(), _turns(), [], [], "타이레놀 뭐야?",
            planner, log_path, timeout, join_timeout=10.0,
        )
    )
    # 사용자 응답(결정·보낸 생각 이벤트)이 기존과 동일하다
    assert shadow_result == base_result
    assert [e.type for e in shadow_events] == [e.type for e in base_events]
    assert [e.text for e in shadow_events] == [e.text for e in base_events]
    rows = [json.loads(line) for line in log_path.read_text(encoding="utf-8").splitlines()]
    assert len(rows) == 1
    row = rows[0]
    # 개인정보 금지: 질문 원문·약 이름이 로그에 남지 않는다
    assert "타이레놀" not in log_path.read_text(encoding="utf-8")
    return row


def test_shadow_match(tmp_path):
    planner = _PlannerLLM(['{"thought": "찾아보려고", "action": "search_our_drugs", "query": "타이레놀"}'])
    row = _run_case(planner, tmp_path)
    assert row["main_action"] == "search_our_drugs"
    assert row["planner_action"] == "search_our_drugs"
    assert row["action_match"] and row["query_match"]
    assert row["planner_error"] is None
    assert row["hint_conflict"] is False
    assert row["model_swap"] is None
    assert get_counts().get("planner_ok") == 1


def test_shadow_mismatch(tmp_path):
    planner = _PlannerLLM(['{"thought": "설명서를 보려고", "action": "lookup_drug_label", "query": "타이레놀"}'])
    row = _run_case(planner, tmp_path)
    assert row["main_action"] == "search_our_drugs"
    assert row["planner_action"] == "lookup_drug_label"
    assert not row["action_match"]
    # 같은 약 이름이라 query는 일치한다 (문자열 자체가 아니라 플래그·해시만 기록)
    assert row["query_match"]
    assert row["query_hash_main"] == row["query_hash_planner"]


def test_shadow_format_error(tmp_path):
    planner = _PlannerLLM(["not json"])
    row = _run_case(planner, tmp_path)
    assert row["planner_action"] is None
    assert row["planner_error"] == "format"
    assert not row["action_match"] and not row["query_match"]


def test_shadow_timeout(tmp_path):
    planner = _PlannerLLM(['{"thought": "찾아보려고", "action": "search_our_drugs", "query": "타이레놀"}'], delay=5.0)
    row = _run_case(planner, tmp_path, timeout=0.2)
    assert row["planner_action"] is None
    assert row["planner_error"] == "timeout"
    assert "planner_error:timeout" in get_counts()


def test_shadow_disabled_is_identical(tmp_path):
    # planner_llm=None이면 스레드·로그 없이 decide()와 완전히 동일하다
    from app.services.chat.plan import decide

    main = _MainLLM()
    base_events, base_result = _drain(decide(main, _prompts(), _turns(), [], [], "타이레놀 뭐야?"))
    main2 = _MainLLM()
    shadow_events, shadow_result = _drain(
        decide_with_shadow(main2, _prompts(), _turns(), [], [], "타이레놀 뭐야?", None, tmp_path / "shadow.jsonl")
    )
    assert shadow_result == base_result
    assert [e.text for e in shadow_events] == [e.text for e in base_events]
    assert not (tmp_path / "shadow.jsonl").exists()
