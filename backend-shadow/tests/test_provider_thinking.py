"""llama.cpp JSON 페이로드의 thinking 명시 테스트 (끄기도 명시해야 서버 기본값에 안 끌려감)."""

from app.providers.llm.base import ChatTurn
from app.providers.llm.llamacpp import LlamaCppLLM


def _llm():
    return LlamaCppLLM("http://127.0.0.1:8080/v1", "medgemma2", 30.0, 512)


def test_nonthink_json_disables_thinking_explicitly():
    payload = _llm()._json_payload("sys", [ChatTurn("user", "q")], {"type": "object"}, 192)
    assert payload["chat_template_kwargs"] == {"enable_thinking": False}
    assert payload["temperature"] == 0
    assert payload["max_tokens"] == 192


def test_think_json_enables_thinking():
    payload = _llm()._json_payload("sys", [ChatTurn("user", "q")], {"type": "object"}, 768, thinking=True)
    assert payload["chat_template_kwargs"] == {"enable_thinking": True}
