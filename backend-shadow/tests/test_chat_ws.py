"""F07 WebSocket 채팅과 대화 기록 API (mock AI·메모리 저장소).

질문하면 서버가 답을 끝까지 만들어 대화 기록에 저장하고, 연결이 끊겨도 이어받기(resume)로 받은 곳부터 다시 받는다.
"""

import time

import pytest

from tests.conftest import assert_error, assert_ok


@pytest.fixture
def token(auth_headers):
    return auth_headers["Authorization"].split()[1]


def _connect(client, token):
    ws = client.websocket_connect("/api/v1/chat/ws")
    conn = ws.__enter__()
    conn.send_json({"type": "auth", "token": token})
    assert conn.receive_json() == {"type": "ready"}
    return ws, conn


def _until_done(conn):
    """done/error가 올 때까지 받은 진행 상황 (연결 확인 ping은 뺀다)."""
    events = []
    while True:
        event = conn.receive_json()
        if event["type"] == "ping":
            continue
        events.append(event)
        if event["type"] in ("done", "error"):
            return events


def _wait_answer(client, headers, conversation_id, timeout=10):
    """서버가 답을 다 만들 때까지 대화 기록을 다시 읽는다."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        detail = assert_ok(client.get(f"/api/v1/chat/conversations/{conversation_id}", headers=headers))
        if detail["messages"][-1]["status"] != "pending":
            return detail
        time.sleep(0.05)
    raise AssertionError("답변이 끝나지 않음")


def test_ws_needs_valid_token(client):
    with client.websocket_connect("/api/v1/chat/ws") as conn:
        conn.send_json({"type": "auth", "token": "가짜"})
        error = conn.receive_json()
        assert error["type"] == "error" and error["error"]["status"] == 401


def test_ws_ask_streams_and_saves_conversation(client, auth_headers, token):
    ws, conn = _connect(client, token)
    try:
        conn.send_json({"type": "ask", "content": "해열진통정 부작용 알려줘"})
        started = conn.receive_json()
        assert started["type"] == "started"
        events = _until_done(conn)
    finally:
        ws.__exit__(None, None, None)

    # 진행 상황에는 답 번호와 순번이 붙는다 (이어받기 때 이 순번부터 다시 받는다)
    assert [e["seq"] for e in events] == list(range(len(events)))
    assert all(e["message_id"] == started["message_id"] for e in events)
    reply = events[-1]["response"]["reply"]

    # 대화 목록·내용에 남는다 (다른 기기에서 로그인해도 보인다)
    items = assert_ok(client.get("/api/v1/chat/conversations", headers=auth_headers))["items"]
    assert items[0]["id"] == started["conversation_id"] and items[0]["title"] == "해열진통정 부작용 알려줘"
    detail = _wait_answer(client, auth_headers, started["conversation_id"])
    assert [(m["role"], m["status"]) for m in detail["messages"]] == [("user", "done"), ("assistant", "done")]
    assert detail["messages"][1]["content"] == reply
    # 답이 끝나면 목록의 '답변 중'(answering)이 꺼진다
    for _ in range(100):
        items = assert_ok(client.get("/api/v1/chat/conversations", headers=auth_headers))["items"]
        if not items[0]["answering"]:
            break
        time.sleep(0.02)
    assert items[0]["answering"] is False


def test_ws_answer_continues_after_disconnect_and_can_be_resumed(client, auth_headers, token):
    # 질문을 보내고 바로 끊는다 (새로고침) — 서버는 답을 끝까지 만든다
    ws, conn = _connect(client, token)
    conn.send_json({"type": "ask", "content": "해열진통정 부작용 알려줘"})
    started = conn.receive_json()
    ws.__exit__(None, None, None)

    detail = _wait_answer(client, auth_headers, started["conversation_id"])
    assert detail["messages"][-1]["status"] == "done"

    # 다시 연결해 이어받기: 받은 곳(2번째)부터 끝까지
    ws, conn = _connect(client, token)
    try:
        conn.send_json({"type": "resume", "message_id": started["message_id"], "from_seq": 2})
        events = _until_done(conn)
    finally:
        ws.__exit__(None, None, None)
    assert events[0]["seq"] == 2 and events[-1]["type"] == "done"
    assert events[-1]["response"]["reply"] == detail["messages"][-1]["content"]


def test_ws_follow_up_uses_saved_history(client, auth_headers, token):
    # 같은 대화방에 이어서 묻는다 (대화 기록은 화면이 아니라 서버가 DB에서 읽는다)
    from app.dependencies import llm_dep
    from app.main import app
    from app.providers.llm.mock import MockLLM

    class _WsRouterLLM(MockLLM):
        def chat_json(self, system, turns, schema, max_tokens=None):
            props = schema.get("properties", {})
            if "verdict" in props:
                question = turns[-1].content
                return {"thought": "판단", "verdict": "rewrite" if "요약" in question else "drugs"}
            if "action" in props:
                return {"thought": "찾아본다", "action": "answer", "query": ""}
            return {}

    old = app.dependency_overrides.get(llm_dep)
    app.dependency_overrides[llm_dep] = lambda: _WsRouterLLM()
    ws, conn = _connect(client, token)
    try:
        conn.send_json({"type": "ask", "content": "해열진통정 뭐야?"})
        started = conn.receive_json()
        _until_done(conn)
        _wait_answer(client, auth_headers, started["conversation_id"])
        conn.send_json({"type": "ask", "conversation_id": started["conversation_id"], "content": "요약해줘"})
        again = conn.receive_json()
        events = _until_done(conn)
    finally:
        ws.__exit__(None, None, None)
        if old is None:
            app.dependency_overrides.pop(llm_dep, None)
        else:
            app.dependency_overrides[llm_dep] = old
    assert again["conversation_id"] == started["conversation_id"]
    # 앞 답변을 대화 기록에서 읽어 요약했다 (도구 없이)
    assert events[-1]["response"]["tools_used"] == ["앞 답변 요약"]
    detail = _wait_answer(client, auth_headers, started["conversation_id"])
    assert [m["role"] for m in detail["messages"]] == ["user", "assistant", "user", "assistant"]


def test_ws_rejects_bad_requests_but_stays_open(client, token):
    ws, conn = _connect(client, token)
    try:
        conn.send_json({"type": "ask", "content": ""})
        error = conn.receive_json()
        assert error["type"] == "error" and error["error"]["code"] == "VALIDATION_ERROR"
        # 남의 대화방·없는 답은 404
        conn.send_json({"type": "ask", "conversation_id": 999999, "content": "q"})
        assert conn.receive_json()["error"]["status"] == 404
        conn.send_json({"type": "resume", "message_id": 999999})
        assert conn.receive_json()["error"]["status"] == 404
        # 연결은 그대로
        conn.send_json({"type": "ping"})
        assert conn.receive_json() == {"type": "pong"}
    finally:
        ws.__exit__(None, None, None)


def test_conversation_api_needs_login_and_deletes(client, auth_headers, token):
    ws, conn = _connect(client, token)
    try:
        conn.send_json({"type": "ask", "content": "해열진통정 뭐야?"})
        started = conn.receive_json()
        _until_done(conn)
    finally:
        ws.__exit__(None, None, None)
    conv_id = started["conversation_id"]
    _wait_answer(client, auth_headers, conv_id)

    # 로그인 필수
    assert_error(client.get("/api/v1/chat/conversations"), 401, "UNAUTHORIZED")
    # 제목 바꾸기: 앞뒤 공백·줄바꿈 정리, 빈 제목·너무 긴 제목은 422, 없는 대화방은 404
    url = f"/api/v1/chat/conversations/{conv_id}"
    renamed = assert_ok(client.patch(url, json={"title": "  해열제\n 정리 "}, headers=auth_headers))
    assert renamed["conversation"]["title"] == "해열제 정리"
    assert assert_ok(client.get(url, headers=auth_headers))["conversation"]["title"] == "해열제 정리"
    assert client.patch(url, json={"title": "   "}, headers=auth_headers).status_code == 422
    assert client.patch(url, json={"title": "가" * 101}, headers=auth_headers).status_code == 422
    assert_error(client.patch("/api/v1/chat/conversations/99999", json={"title": "x"}, headers=auth_headers), 404, "NOT_FOUND")
    # 남의 대화방은 저장소가 막는다 (test_chat_history). 지우면 내용도 사라진다
    assert assert_ok(client.delete(f"/api/v1/chat/conversations/{conv_id}", headers=auth_headers))["id"] == conv_id
    assert_error(client.get(f"/api/v1/chat/conversations/{conv_id}", headers=auth_headers), 404, "NOT_FOUND")
    assert_error(client.delete(f"/api/v1/chat/conversations/{conv_id}", headers=auth_headers), 404, "NOT_FOUND")


def test_chat_models_lists_registered_models_default_first(client, auth_headers):
    body = assert_ok(client.get("/api/v1/chat/models", headers=auth_headers))
    ids = [m["id"] for m in body["models"]]
    assert ids[0] == body["default"] and {"medgemma", "medgemma2"} <= set(ids)
    assert {m["id"]: m["label"] for m in body["models"]}["medgemma2"] == "MedGemma 2 E4B"
    # AI가 mock이면 모두 고를 수 있다
    assert all(m["available"] for m in body["models"])
    assert_error(client.get("/api/v1/chat/models"), 401, "UNAUTHORIZED")


def test_chat_models_unknown_when_llama_does_not_answer(client, auth_headers, monkeypatch):
    """llama 서버에 묻지 못하면 '모름'으로 보고 모두 고를 수 있게 둔다. 설정에 없는 모델만 고를 수 없다."""
    from app.core import config, llm_server

    real = config.Settings.is_mock
    monkeypatch.setattr(config.Settings, "is_mock", lambda self, part: False if part == "llm" else real(self, part))
    monkeypatch.setattr(llm_server, "served_models", lambda _url: None)
    assert all(m["available"] for m in assert_ok(client.get("/api/v1/chat/models", headers=auth_headers))["models"])
    monkeypatch.setattr(llm_server, "served_models", lambda _url: {"medgemma"})
    available = {m["id"]: m["available"] for m in assert_ok(client.get("/api/v1/chat/models", headers=auth_headers))["models"]}
    assert available["medgemma"] and not available["medgemma2"]


def test_ws_ask_with_chosen_model(client, auth_headers, token, monkeypatch):
    from app.routers import chat as chat_router

    chosen = []
    real = chat_router.chat_model_parts

    def spy(settings, model=None):
        chosen.append(model)
        return real(settings, model)

    monkeypatch.setattr(chat_router, "chat_model_parts", spy)
    ws, conn = _connect(client, token)
    try:
        conn.send_json({"type": "ask", "content": "타이레놀 부작용 알려줘", "model": "medgemma2"})
        started = conn.receive_json()
        assert started["type"] == "started"
        assert _until_done(conn)[-1]["type"] == "done"
        assert chosen == ["medgemma2"]
        # 답한 모델을 대화 기록에 남긴다 (그 대화를 열면 화면이 이 모델을 고른다)
        detail = assert_ok(client.get(f"/api/v1/chat/conversations/{started['conversation_id']}", headers=auth_headers))
        assert detail["messages"][-1]["extra"]["model"] == "medgemma2"
        # 프롬프트가 등록되지 않은 모델은 질문을 저장하기 전에 거절
        before = len(assert_ok(client.get("/api/v1/chat/conversations", headers=auth_headers))["items"])
        conn.send_json({"type": "ask", "content": "q", "model": "없는모델"})
        error = conn.receive_json()
        assert error["type"] == "error" and error["error"]["code"] == "MODEL_NOT_FOUND"
        assert len(assert_ok(client.get("/api/v1/chat/conversations", headers=auth_headers))["items"]) == before
    finally:
        ws.__exit__(None, None, None)
