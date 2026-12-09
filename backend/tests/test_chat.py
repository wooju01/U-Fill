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
    # 위키백과를 찾아봤으면 0건이어도 사용한 도구에 보인다
    assert body["tools_used"] == ["약 정보 검색", "백과사전 검색"]


def test_chat_falls_back_to_web(client):
    # 우리 데이터에 없는 약은 웹 검색 결과로 답하고, 확인되지 않은 정보라고 알린다
    messages = [{"role": "user", "content": "타이레놀이 뭐야?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["sources"] == [] and body["web_sources"][0]["url"].startswith("https://")
    assert body["tools_used"] == ["약 정보 검색", "백과사전 검색"]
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
    """도구 고르기와 답변을 기록하는 가짜 LLM."""

    def __init__(self, tool):
        self.tool, self.systems = tool, []

    def chat_json(self, system, turns, schema):
        return {"tool": self.tool}

    def chat(self, system, turns):
        self.systems.append(system)
        return "확인해 드릴게요."


def _use_llm(llm):
    from app.dependencies import llm_dep
    from app.main import app

    app.dependency_overrides[llm_dep] = lambda: llm


def test_agent_checks_interactions_with_rules(client):
    # 내 약(해열진통정·항응고정) + 질문의 약(소염진통정=아스피린) → 규칙이 와파린+아스피린 병용금기를 찾는다
    llm = _PlanningLLM("check_interactions")
    _use_llm(llm)
    messages = [{"role": "user", "content": "소염진통정이랑 내 약 같이 먹어도 돼?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["tools_used"] == ["같이 먹어도 되는지 확인"]
    assert "병용금기" in llm.systems[-1] and "와파린" in llm.systems[-1]


def test_agent_reads_my_meds(client):
    llm = _PlanningLLM("get_my_meds")
    _use_llm(llm)
    body = assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "내가 뭐 먹고 있지?"}]}))
    assert body["tools_used"] == ["내 복약 목록"] and "항응고정 (예시)" in llm.systems[-1]


def test_agent_small_talk_uses_no_tool(client):
    llm = _PlanningLLM("none")
    _use_llm(llm)
    body = assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "안녕!"}]}))
    assert body["tools_used"] == [] and body["reply"] == "확인해 드릴게요."


def test_agent_keyword_rule_comes_before_ai(client):
    # 키워드 규칙에 걸리면 AI가 다른 도구를 골라도 규칙을 따른다
    llm = _PlanningLLM("get_my_meds")
    _use_llm(llm)
    messages = [{"role": "user", "content": "항응고정 먹고 술 마셔도 돼?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["tools_used"] == ["음식 주의 정보"]


def test_agent_invalid_plan_falls_back_to_search(client):
    # 규칙에 안 걸리고 AI가 없는 도구 이름을 고르면 약 정보 검색
    llm = _PlanningLLM("없는_도구")
    _use_llm(llm)
    body = assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "와파린 알려줘"}]}))
    assert body["tools_used"] == ["약 정보 검색"] and body["sources"]


def test_agent_adds_safety_note_to_overconfident_reply(client):
    class SureLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "같이 드셔도 괜찮습니다."

    _use_llm(SureLLM("check_interactions"))
    messages = [{"role": "user", "content": "소염진통정이랑 내 약 같이 먹어도 돼?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert "안전하다는 뜻은 아니에요" in body["reply"]


def test_food_tool_does_not_answer_with_my_meds_for_unknown_drug(client):
    # 모르는 약(타이레놀)의 음식 질문에 내 약 정보로 대신 답하지 않는다
    llm = _PlanningLLM("get_food_cautions")
    _use_llm(llm)
    messages = [{"role": "user", "content": "타이레놀 먹고 술 마셔도 돼?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    # 음식 도구가 못 찾으면 약 정보 검색 → 웹 검색으로 이어진다 (mock 웹 결과)
    assert body["tools_used"] == ["음식 주의 정보", "약 정보 검색", "백과사전 검색"] and body["web_sources"]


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
    _use_llm(QuotingLLM("search_drug_info"))
    body = assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "판콜에이가 뭐야?"}]}))
    assert "300.0mg" in body["reply"] and body["web_sources"]


def test_chat_web_answer_blocks_number_not_in_source(client):
    # 근거에 성분량이 있어도, 근거에 없는 복용 횟수를 지어내면 막는다
    from app.dependencies import web_search_dep
    from app.main import app

    class DosingLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "아세트아미노펜 300.0mg이 들어 있으니 하루 3번 드세요."

    app.dependency_overrides[web_search_dep] = lambda: _NumberWeb()
    _use_llm(DosingLLM("search_drug_info"))
    body = assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "판콜에이가 뭐야?"}]}))
    assert "보여 드리지 않습니다" in body["reply"]
