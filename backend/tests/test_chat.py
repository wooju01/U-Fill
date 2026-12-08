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


def test_chat_falls_back_to_web(client):
    # 우리 데이터에 없는 약은 웹 검색 결과로 답하고, 확인되지 않은 정보라고 알린다
    messages = [{"role": "user", "content": "타이레놀이 뭐야?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["sources"] == [] and body["web_sources"][0]["url"].startswith("https://")
    assert body["reply"].startswith("[mock 답변]")
    # 안내 문구는 답변 글이 아니라 화면이 web_sources를 보고 표시한다 (대화 기록에 섞여 중복되지 않도록)
    assert "확인되지 않은" not in body["reply"]


def test_chat_web_answer_blocks_numbers(client):
    # 웹 근거로 만든 답변에는 숫자를 하나도 허용하지 않는다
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
    # 이번 질문에 약 이름이 없어도 앞 질문의 약 이름으로 근거를 찾는다
    messages = [
        {"role": "user", "content": "와파린 먹을 때 조심할 거 있어?"},
        {"role": "assistant", "content": "출혈에 주의하세요."},
        {"role": "user", "content": "그럼 술은 마셔도 돼?"},
    ]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["sources"] and body["sources"][0]["product_name"] == "항응고정 (예시)"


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
