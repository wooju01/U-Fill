from tests.conftest import assert_error, assert_ok


def test_chat_answers_with_sources(client):
    messages = [{"role": "user", "content": "와파린 먹을 때 조심할 거 있어?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert not body["emergency"]
    assert body["reply"].startswith("[mock 답변]")
    assert body["sources"][0]["product_name"] == "항응고정 (예시)"


def test_chat_keeps_history(client):
    messages = [
        {"role": "user", "content": "와파린이 뭐야?"},
        {"role": "assistant", "content": "항응고제입니다."},
        {"role": "user", "content": "와파린이랑 같이 먹으면 안 되는 거 있어?"},
    ]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert "지난 대화 참고" in body["reply"]


class _EmptyWeb:
    def search(self, query, max_results):
        return []


def test_chat_without_any_sources_skips_ai(client):
    # 우리 데이터도, 웹 검색도 0건이면 AI를 부르지 않는다
    from app.dependencies import web_search_dep
    from app.main import app

    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    messages = [{"role": "user", "content": "오늘 날씨 어때?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["sources"] == [] and body["web_sources"] == [] and not body["reply"].startswith("[mock")
    # AI(mock)가 계획을 못 내면 규칙이 우리 데이터 → 식약처 → 백과사전 순서로 찾는다. 0건이어도 사용한 도구에 보인다
    assert body["tools_used"] == ["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]


def test_chat_falls_back_to_web(client):
    # 우리 데이터에 없는 약은 웹 검색 결과로 답하고, 확인되지 않은 정보라고 알린다
    messages = [{"role": "user", "content": "타이레놀이 뭐야?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["sources"] == [] and body["web_sources"][0]["url"].startswith("https://")
    assert body["tools_used"] == ["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]
    assert body["reply"].startswith("[mock 답변]")
    # 안내 문구는 답변 글이 아니라 화면이 web_sources를 보고 표시한다 (대화 기록에 섞여 중복되지 않도록)
    assert "확인되지 않은" not in body["reply"]


def test_chat_web_answer_blocks_ungrounded_numbers(client):
    # 백과사전 근거에 없는 숫자(지어낸 용량)는 막는다
    from app.dependencies import llm_dep
    from app.main import app
    from app.providers.llm.mock import MockLLM

    class InventingLLM(MockLLM):
        def chat(self, system, turns):
            return "성인은 한 번에 1알 드세요."

    app.dependency_overrides[llm_dep] = lambda: InventingLLM()
    messages = [{"role": "user", "content": "타이레놀 몇 알 먹어?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert "보여 드리지 않습니다" in body["reply"] and body["web_sources"]


def test_chat_emergency_skips_ai(client):
    messages = [{"role": "user", "content": "약을 한꺼번에 많이 먹었어요"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["emergency"] and "119" in body["reply"] and body["sources"] == []


def test_chat_last_message_must_be_user(client):
    messages = [{"role": "assistant", "content": "안녕하세요"}]
    assert_error(client.post("/api/v1/chat", json={"messages": messages}), 422, "VALIDATION_ERROR")


def test_chat_follow_up_uses_previous_question(client):
    # 이번 질문에 약 이름이 없어도 앞 질문의 약 이름으로 찾는다 (음식 질문 → 음식 주의 도구)
    messages = [
        {"role": "user", "content": "와파린 먹을 때 조심할 거 있어?"},
        {"role": "assistant", "content": "출혈에 주의하세요."},
        {"role": "user", "content": "그럼 술은 마셔도 돼?"},
    ]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["tools_used"] == ["음식 주의 정보"] and body["reply"].startswith("[mock 답변]")


def test_chat_blocks_ungrounded_numbers(client):
    # AI가 근거에 없는 숫자(용량·횟수)를 만들면 답변을 막는다
    from app.dependencies import llm_dep
    from app.main import app
    from app.providers.llm.mock import MockLLM

    class InventingLLM(MockLLM):
        def chat(self, system, turns):
            return "하루 3번, 한 번에 2알 드세요."

    app.dependency_overrides[llm_dep] = lambda: InventingLLM()
    messages = [{"role": "user", "content": "해열진통정 하루에 몇 알 먹어?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert "보여 드리지 않습니다" in body["reply"] and body["sources"]


class _PlanningLLM:
    """단계마다 정해 둔 행동을 차례로 내고, 계획·답변 프롬프트를 기록하는 가짜 LLM. 목록이 끝나면 answer."""

    def __init__(self, *actions):
        self.actions, self.plans, self.systems = list(actions), [], []

    def chat_json(self, system, turns, schema):
        self.plans.append(system)
        action = self.actions.pop(0) if self.actions else "answer"
        if isinstance(action, tuple):
            action, query = action
        else:
            query = ""
        return {"thought": f"{action}을(를) 해 본다", "action": action, "query": query}

    def chat(self, system, turns):
        self.systems.append(system)
        return "확인해 드릴게요."


def _use_llm(llm):
    from app.dependencies import llm_dep
    from app.main import app

    app.dependency_overrides[llm_dep] = lambda: llm


def _ask(client, text):
    return assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": text}]}))


def test_agent_checks_interactions_with_rules(client):
    # 내 약(해열진통정·항응고정) + 질문의 약(소염진통정=아스피린) → 규칙이 와파린+아스피린 병용금기를 찾는다
    llm = _PlanningLLM("check_interactions")
    _use_llm(llm)
    body = _ask(client, "소염진통정이랑 내 약 같이 먹어도 돼?")
    assert body["tools_used"] == ["같이 먹어도 되는지 확인"]
    assert "병용금기" in llm.systems[-1] and "와파린" in llm.systems[-1]


def test_agent_reads_my_meds(client):
    llm = _PlanningLLM("get_my_meds")
    _use_llm(llm)
    body = _ask(client, "내가 뭐 먹고 있지?")
    assert body["tools_used"] == ["내 복약 목록"] and "항응고정 (예시)" in llm.systems[-1]


def test_agent_small_talk_uses_no_tool(client):
    llm = _PlanningLLM("none")
    _use_llm(llm)
    body = _ask(client, "안녕!")
    assert body["tools_used"] == [] and body["reply"] == "확인해 드릴게요."


def test_agent_gets_keyword_hint_but_decides_itself(client):
    # 키워드 규칙은 힌트로만 들어가고, AI가 고른 도구를 따른다
    llm = _PlanningLLM("get_food_cautions")
    _use_llm(llm)
    body = _ask(client, "항응고정이랑 같이 먹으면 안 되는 음식 있어?")
    assert "[힌트]" in llm.plans[0] and "check_interactions" in llm.plans[0] and "get_food_cautions" in llm.plans[0]
    assert body["tools_used"] == ["음식 주의 정보"]


def test_agent_follows_hint_when_ai_format_is_wrong(client):
    # AI가 없는 행동을 내면 그때만 규칙(힌트 첫 번째)이 정한다
    llm = _PlanningLLM("없는_도구")
    _use_llm(llm)
    body = _ask(client, "항응고정 먹고 술 마셔도 돼?")
    assert body["tools_used"] == ["음식 주의 정보"]
    assert body["steps"][0]["by_rule"] and body["steps"][0]["thought"].startswith("(규칙)")


def test_agent_invalid_plan_without_hint_searches_our_drugs(client):
    llm = _PlanningLLM("없는_도구")
    _use_llm(llm)
    body = _ask(client, "와파린 알려줘")
    assert body["tools_used"] == ["우리 약 정보 검색"] and body["sources"]


def test_agent_runs_several_tools_and_sees_previous_results(client):
    # AI가 여러 도구를 차례로 부르고, 다음 계획 때 앞 결과를 본다
    llm = _PlanningLLM(("search_our_drugs", "와파린"), ("get_food_cautions", "와파린"))
    _use_llm(llm)
    body = _ask(client, "와파린 알려주고 피해야 할 음식도 알려줘")
    assert body["tools_used"] == ["우리 약 정보 검색", "음식 주의 정보"]
    assert "항응고정 (예시)" in llm.plans[1]  # 두 번째 계획에 첫 도구 결과가 들어 있다
    assert [s["query"] for s in body["steps"]] == ["와파린", "와파린"]
    assert "[우리 약 정보 검색]" in llm.systems[-1] and "[음식 주의 정보]" in llm.systems[-1]


def test_agent_cannot_answer_without_any_result(client):
    # 결과 하나 없이 answer를 고르면 규칙이 약 정보 순서로 이어 간다
    llm = _PlanningLLM("search_our_drugs", "answer")
    _use_llm(llm)
    body = _ask(client, "타이레놀 부작용 알려줘")
    assert body["tools_used"] == ["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]
    assert body["steps"][1]["by_rule"] and body["web_sources"]


def test_agent_repeating_same_search_is_redirected(client):
    llm = _PlanningLLM(("search_our_drugs", "타이레놀"), ("search_our_drugs", "타이레놀"))
    _use_llm(llm)
    body = _ask(client, "타이레놀 부작용 알려줘")
    assert body["tools_used"][:2] == ["우리 약 정보 검색", "식약처 약 설명서"]


def test_agent_stops_after_max_steps(client):
    from app.services.chat import MAX_STEPS

    llm = _PlanningLLM(*[("get_my_meds", f"q{i}") for i in range(10)])
    _use_llm(llm)
    body = _ask(client, "내 약 계속 보여줘")
    assert len(body["tools_used"]) == MAX_STEPS and len(llm.systems) == 1


def test_agent_adds_safety_note_to_overconfident_reply(client):
    class SureLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "같이 드셔도 괜찮습니다."

    _use_llm(SureLLM("check_interactions"))
    body = _ask(client, "소염진통정이랑 내 약 같이 먹어도 돼?")
    assert "안전하다는 뜻은 아니에요" in body["reply"]


def test_food_tool_does_not_answer_with_my_meds_for_unknown_drug(client):
    # 모르는 약(타이레놀)의 음식 질문에 내 약 정보로 대신 답하지 않는다
    llm = _PlanningLLM("get_food_cautions")
    _use_llm(llm)
    body = _ask(client, "타이레놀 먹고 술 마셔도 돼?")
    # 음식 도구가 못 찾고 AI가 answer를 내면 규칙이 우리 데이터 → 식약처 → 백과사전으로 이어 간다 (mock 웹 결과)
    assert body["tools_used"] == ["음식 주의 정보", "우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]
    assert body["web_sources"]


class _NumberWeb:
    """숫자가 들어 있는 백과사전 결과를 돌려주는 가짜 검색."""

    def search(self, query, max_results):
        from app.providers.web_search.base import WebResult

        return [WebResult("판콜에이내복액 - 네이버 지식백과", "https://terms.naver.com/x", "1병 (30mL) 중 아세트아미노펜 300.0mg")]


def test_chat_web_answer_allows_numbers_in_source(client):
    # 백과사전 근거에 실제로 있는 숫자(성분량)는 허용한다
    from app.dependencies import web_search_dep
    from app.main import app

    class QuotingLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "판콜에이내복액 1병에는 아세트아미노펜 300.0mg이 들어 있어요."

    app.dependency_overrides[web_search_dep] = lambda: _NumberWeb()
    _use_llm(QuotingLLM("search_encyclopedia"))
    body = _ask(client, "판콜에이가 뭐야?")
    assert "300.0mg" in body["reply"] and body["web_sources"]


def test_chat_web_answer_blocks_number_not_in_source(client):
    # 근거에 성분량이 있어도, 근거에 없는 복용 횟수를 지어내면 막는다
    from app.dependencies import web_search_dep
    from app.main import app

    class DosingLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "아세트아미노펜 300.0mg이 들어 있으니 하루 3번 드세요."

    app.dependency_overrides[web_search_dep] = lambda: _NumberWeb()
    _use_llm(DosingLLM("search_encyclopedia"))
    body = _ask(client, "판콜에이가 뭐야?")
    assert "보여 드리지 않습니다" in body["reply"]


def test_chat_adds_note_when_ai_says_no_side_effects(client):
    class NoEffectLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "등록된 정보에서는 확인된 부작용이 없습니다."

    _use_llm(NoEffectLLM("search_our_drugs"))
    body = _ask(client, "와파린 부작용 있어?")
    assert "부작용이 없다는 뜻은 아니에요" in body["reply"]


def test_chat_answers_from_drug_label_before_web(client):
    # 우리 데이터에 없으면 백과사전보다 식약처 약 설명서를 먼저 쓴다 (mock: '감기약'에만 예시 결과)
    body = _ask(client, "감기약 부작용 알려줘")
    assert body["tools_used"] == ["우리 약 정보 검색", "식약처 약 설명서"]
    assert body["web_sources"] == [] and body["sources"] == []
    assert [s["section_type"] for s in body["label_sources"]] == ["부작용"]
    assert body["label_sources"][0]["product_name"] == "종합감기정 (예시)"


def test_agent_retries_with_question_when_ai_query_finds_nothing(client):
    # AI가 검색어를 바꿔 적어 못 찾으면 원래 질문으로 다시 찾는다 (항응고정 → 비타민K 채소)
    llm = _PlanningLLM(("get_food_cautions", "항응고제 음식"))
    _use_llm(llm)
    body = _ask(client, "항응고정이랑 같이 먹으면 안 되는 음식 있어?")
    assert body["tools_used"] == ["음식 주의 정보"] and body["steps"][0]["found"]
    assert "비타민K" in llm.systems[-1]


def test_agent_same_drug_with_extra_words_counts_as_repeat(client):
    # '와파린' 다음 '와파린 주의사항'은 같은 검색으로 보고, 이미 찾았으니 답한다
    llm = _PlanningLLM(("search_our_drugs", "와파린"), ("search_our_drugs", "와파린 주의사항"))
    _use_llm(llm)
    body = _ask(client, "와파린 먹을 때 조심할 거 있어?")
    assert body["tools_used"] == ["우리 약 정보 검색"]


def test_agent_cannot_treat_drug_question_as_small_talk(client):
    # 인사·감사 표현이 없는데 AI가 잡담(none)으로 보면 규칙이 약 정보를 찾게 한다
    llm = _PlanningLLM("none")
    _use_llm(llm)
    body = _ask(client, "타이레놀은 하루에 몇개씩먹어야해?")
    assert body["steps"][0]["by_rule"] and body["tools_used"][0] == "우리 약 정보 검색"


def _stream(client, text):
    import json

    res = client.post("/api/v1/chat/stream", json={"messages": [{"role": "user", "content": text}]})
    assert res.status_code == 200 and res.headers["content-type"].startswith("application/x-ndjson")
    return [json.loads(line) for line in res.text.splitlines() if line]


def test_chat_stream_reports_progress_then_answer(client):
    from app.schemas.common import DISCLAIMER

    llm = _PlanningLLM(("search_our_drugs", "와파린"))
    _use_llm(llm)
    events = _stream(client, "와파린 먹을 때 조심할 거 있어?")
    types = [e["type"] for e in events]
    assert types == ["status", "thinking", "tool", "tool_done", "thinking", "answering", "done"]
    tool, tool_done = events[2], events[3]
    assert tool["step"]["tool"] == "우리 약 정보 검색" and tool["step"]["thought"] and not tool["step"]["found"]
    assert tool_done["step"]["found"]
    done = events[-1]["response"]
    assert done["disclaimer"] == DISCLAIMER and done["reply"] == "확인해 드릴게요." and done["sources"]


def test_chat_stream_emergency_sends_only_done(client):
    events = _stream(client, "약을 한꺼번에 많이 먹었어요")
    assert [e["type"] for e in events] == ["done"] and events[0]["response"]["emergency"]


def test_chat_stream_error_is_last_line_in_standard_format(client):
    class BrokenLLM(_PlanningLLM):
        def chat_json(self, system, turns, schema):
            raise RuntimeError("모델 서버 꺼짐")

    _use_llm(BrokenLLM())
    events = _stream(client, "와파린 알려줘")
    error = events[-1]
    assert error["type"] == "error" and error["error"]["code"] == "INTERNAL_ERROR"
    assert set(error["error"]) == {"code", "message", "status", "request_id", "details"}


def test_chat_stream_validates_request(client):
    res = client.post("/api/v1/chat/stream", json={"messages": [{"role": "assistant", "content": "안녕"}]})
    assert_error(res, 422, "VALIDATION_ERROR")
