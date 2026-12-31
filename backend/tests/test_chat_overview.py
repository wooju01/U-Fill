"""(2026-12-31) 약 하나를 통째로 물으면 항목별 정리('- **효능**: …')를 다시 쓴다.

칸은 AI가 채우고(JSON), 코드가 칸마다 근거를 확인해 줄을 만든다(compose_overview).
웹 검색 자료로도 칸 모양을 쓰고 머리줄에 '웹 검색(백과사전)'이라고 밝힌다.
"""

import json

from tests.conftest import assert_ok
from tests.test_chat import _login, _PlanningLLM, _stream, _use_llm  # noqa: F401 (_login: 로그인한 상태로 부름)


class _OverviewLLM(_PlanningLLM):
    """도구 고르기는 정해 둔 대로, 항목별 정리 칸은 정해 둔 값으로 채우는 가짜 LLM."""

    def __init__(self, fields, *actions):
        super().__init__(*actions)
        self.fields, self.overview_calls = fields, 0

    def chat_json(self, system, turns, schema, max_tokens=None):
        if "common_side_effects" in schema.get("properties", {}):
            self.overview_calls += 1
            return self.fields
        return super().chat_json(system, turns, schema, max_tokens)


def _fields(**changes):
    base = {
        "efficacy": [], "usage": "", "avoid": [], "caution": [], "common_side_effects": [],
        "serious_side_effects": [], "key_points": [], "interactions": [], "special": [],
    }
    return {**base, **changes}


def _ask(client, text):
    return assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": text}]}))


def test_is_overview_only_for_whole_drug_questions():
    from app.services.chat import is_overview

    assert is_overview("프라네어캡슐")
    assert is_overview("트라젠타정 뭐야?")
    assert is_overview("데파코트 효과는 뭐야?")
    assert not is_overview("프라네어캡슐 부작용 알려줘")
    assert not is_overview("리리카 먹으면 졸려?")
    # 두 약을 견주거나 같이 먹는 질문은 칸 모양이 아니다
    assert not is_overview("트라젠타랑 자디앙 차이가 뭐야?")
    assert not is_overview("크레스토하고 라믹탈 같이 먹어도 돼?")
    assert not is_overview("그중에 어떤 약이야?")


def test_whole_drug_question_answers_with_labeled_lines(client):
    # 우리 약 데이터(mock '해열진통정 500mg (예시)')로 항목별 정리. AI는 칸만 채우고 글은 쓰지 않는다
    fields = _fields(efficacy=["효능 설명 자리"], common_side_effects=["부작용 설명 자리", "변비"])  # '변비'는 근거에 없어 뺀다
    llm = _OverviewLLM(fields, ("search_our_drugs", "해열진통정"))
    _use_llm(llm)
    body = _ask(client, "해열진통정 뭐야?")
    assert llm.overview_calls == 1 and llm.systems == []
    assert "**[해열진통정 500mg (예시)](drug:" in body["reply"] and "정리했어요" in body["reply"]
    assert "- **효능**: 효능 설명 자리에 쓰는 약이에요." in body["reply"]
    assert "- **흔한 부작용**: 부작용 설명 자리 등" in body["reply"]
    assert "변비" not in body["reply"]


def test_overview_falls_back_to_prose_when_cells_not_grounded(client):
    # 확인된 칸이 2개 미만이면 글로 답한다
    llm = _OverviewLLM(_fields(efficacy=["근거에 없는 효능"]), ("search_our_drugs", "해열진통정"))
    _use_llm(llm)
    body = _ask(client, "해열진통정 뭐야?")
    assert llm.overview_calls == 1 and llm.systems and "**효능**" not in body["reply"]


def test_specific_or_compare_question_does_not_use_overview(client):
    llm = _OverviewLLM(_fields(), ("search_our_drugs", "해열진통정"))
    _use_llm(llm)
    _ask(client, "해열진통정 부작용 알려줘")
    assert llm.overview_calls == 0


def test_web_only_overview_says_it_came_from_web_search(client):
    # 웹 검색 자료뿐이어도 칸 모양으로 정리하고, 머리줄에 웹 검색(백과사전)에서 찾았다고 밝힌다 (사용자 결정)
    from app.dependencies import web_search_dep
    from app.main import app
    from app.providers.web_search.base import WebResult, WebSearchProvider

    class _DrugWeb(WebSearchProvider):
        def search(self, query, max_results):
            return [WebResult(
                title="데파코트서방정250mg(디발프로엑스나트륨) - 의약품 사전",
                url="https://terms.naver.com/",
                snippet="1. 복합 부분발작 치료, 조증 치료. 이상반응: 구역, 졸음, 떨림이 나타날 수 있다.",
            )]

    app.dependency_overrides[web_search_dep] = lambda: _DrugWeb()
    fields = _fields(efficacy=["복합 부분발작", "조증"], common_side_effects=["구역", "졸음"])
    llm = _OverviewLLM(fields, ("search_encyclopedia", "데파코트"))
    _use_llm(llm)
    body = _ask(client, "데파코트 뭐야?")
    assert llm.overview_calls == 1
    assert "**데파코트서방정250mg** — 웹 검색(백과사전)에서 찾은 내용을 정리했어요" in body["reply"]
    assert "- **효능**: 복합 부분발작, 조증에 쓰는 약이에요." in body["reply"]
    assert body["web_sources"]


def test_overview_title_for_label_and_web():
    from app.services.chat.overview import _overview_title

    label = "[식약처 e약은요 · 식약처 DUR] 데파코트서방정250mg (한국애브비)\n- 효능: 발작"
    assert _overview_title(label, {"데파코트서방정250mg": 7}).startswith("**[데파코트서방정250mg](drug:7)** — 식약처 e약은요")
    web = "- 데파코트서방정250mg(디발프로엑스나트륨) - 의약품 사전: 1. 단독 또는 …"
    title = _overview_title(web, from_web=True)
    assert title.startswith("**데파코트서방정250mg** — 웹 검색(백과사전)")
    assert "약사에게 확인" in title
    assert _overview_title("- 아무 글", from_web=False) is None


def test_overview_streams_field_names_not_contents(client):
    # 칸을 받는 동안 '지금 채우는 칸 이름'만 알리고, 검사 전 칸 내용(근거 없는 '변비')은 보내지 않는다
    fields = _fields(efficacy=["효능 설명 자리"], common_side_effects=["부작용 설명 자리", "변비"])

    class StreamingOverviewLLM(_OverviewLLM):
        def chat_json_stream(self, system, turns, schema, max_tokens=None):
            if "common_side_effects" not in schema.get("properties", {}):
                yield from super().chat_json_stream(system, turns, schema, max_tokens)
                return
            self.overview_calls += 1
            text = json.dumps(self.fields, ensure_ascii=False)
            for i in range(0, len(text), 5):
                yield text[i : i + 5]

    _use_llm(StreamingOverviewLLM(fields, ("search_our_drugs", "해열진통정")))
    events = _stream(client, "해열진통정 뭐야?")
    progress = [e["message"] for e in events if e["type"] == "answering"]
    assert any("흔한 부작용 정리하는 중" in m for m in progress)
    deltas = "".join(e["text"] for e in events if e["type"] == "delta")
    assert "**효능**" in deltas and "변비" not in json.dumps(events, ensure_ascii=False)


def test_overview_thinking_is_sent_as_reasoning():
    """칸 채우기에서 모델이 생각하면 생각 조각을 reasoning으로 보내고, 칸 JSON에는 섞지 않는다."""
    from app.prompts import prompts_for
    from app.providers.llm.base import LLMProvider
    from app.services.chat.overview import _overview_reply

    class _ThinkingCells(LLMProvider):
        def chat(self, system, turns):
            return ""

        def chat_json_stream_parts(self, system, turns, schema, max_tokens=None):
            yield ("reasoning", "Pick efficacy first.")
            yield ("answer", "{}")  # 빈 칸 → 확인된 줄이 없어 글로 돌아감

    events = []
    gen = _overview_reply(_ThinkingCells(), prompts_for("medgemma"), "[식약처 e약은요] 해열진통정 (예시)\n효능: 두통", False)
    try:
        while True:
            events.append(next(gen))
    except StopIteration as end:
        assert end.value is None
    assert [e.text for e in events if e.type == "reasoning"] == ["Pick efficacy first."]


def test_overview_cut_at_token_limit_keeps_finished_fields():
    """칸 채우기가 출력 한도에서 끊기면 끝까지 쓴 칸만 살리고, 쓰다 만 칸은 버린다 (실측 E4B 클래신정, 2026-12-16)."""
    from app.services.chat.overview import _finished_fields

    raw = '{\n  "efficacy": ["두통, 치통"],\n  "usage": "성인 1회 1정 \\"식후\\"",\n  "avoid": ["이 약에 과민반응이 있는 환자, 테르페나딘, 시'
    assert _finished_fields(raw) == {"efficacy": ["두통, 치통"], "usage": '성인 1회 1정 "식후"'}
    assert _finished_fields('{"efficacy": ["두통"') is None
    assert _finished_fields("") is None


def test_partial_overview_tells_some_fields_are_missing():
    """끊겨서 앞 칸만 정리했으면 빠진 칸이 있다고 알린다 (부작용 칸이 없는 걸 부작용이 없는 걸로 읽지 않게)."""
    from app.prompts import prompts_for
    from app.providers.llm.base import LLMProvider
    from app.services.chat.overview import PARTIAL_OVERVIEW_NOTE, _overview_reply

    context = "[식약처 e약은요] 예시정 (예시)\n- 효능: 두통, 치통에 사용합니다.\n- 용법: 성인 1회 1정, 1일 3회 복용합니다."

    class _CutCells(LLMProvider):
        def chat(self, system, turns):
            return ""

        def chat_json_stream_parts(self, system, turns, schema, max_tokens=None):
            yield ("answer", '{"efficacy": ["두통", "치통"], "usage": "성인 1회 1정, 1일 3회", "avoid": ["이 약에 과민')

    gen = _overview_reply(_CutCells(), prompts_for("medgemma"), context, False)
    try:
        while True:
            next(gen)
    except StopIteration as end:
        reply = end.value
    assert reply and "- **효능**: 두통, 치통" in reply and "- **용법**:" in reply
    assert PARTIAL_OVERVIEW_NOTE in reply
    assert reply.index(PARTIAL_OVERVIEW_NOTE) < reply.rindex("상담")
