"""llama.cpp 클라이언트 테스트. 진짜 서버 대신 httpx 가짜 응답(MockTransport)을 쓴다."""

import json

import httpx
import pytest

from app.core.exceptions import AppError
from app.providers.embedding.llamacpp import LlamaCppEmbedding
from app.providers.llm.base import ChatTurn
from app.providers.llm.llamacpp import LlamaCppLLM

BASE = "http://llm.test/v1"


def _transport(handler):
    return httpx.MockTransport(handler)


def test_chat_sends_model_and_messages():
    seen = {}

    def handler(request: httpx.Request) -> httpx.Response:
        seen["url"] = str(request.url)
        seen["body"] = json.loads(request.content)
        return httpx.Response(200, json={"choices": [{"message": {"content": " 답변입니다. "}}]})

    llm = LlamaCppLLM(BASE, "medgemma", 5, transport=_transport(handler))
    assert llm.chat("시스템", [ChatTurn("user", "질문")]) == "답변입니다."
    assert seen["url"] == f"{BASE}/chat/completions"
    assert seen["body"]["model"] == "medgemma"
    assert [m["role"] for m in seen["body"]["messages"]] == ["system", "user"]


def test_chat_server_down_is_503():
    def handler(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("refused", request=request)

    llm = LlamaCppLLM(BASE, "medgemma", 5, transport=_transport(handler))
    with pytest.raises(AppError) as err:
        llm.generate("시스템", "질문")
    assert err.value.status == 503 and err.value.code == "LLM_UNAVAILABLE"


def test_chat_server_error_is_502():
    llm = LlamaCppLLM(BASE, "medgemma", 5, transport=_transport(lambda r: httpx.Response(500, text="boom")))
    with pytest.raises(AppError) as err:
        llm.generate("시스템", "질문")
    assert err.value.code == "LLM_ERROR"


def test_embedding_returns_vectors_in_order():
    def handler(request: httpx.Request) -> httpx.Response:
        body = json.loads(request.content)
        assert body["model"] == "bge-m3"
        return httpx.Response(200, json={"data": [{"index": 1, "embedding": [0.0, 1.0]}, {"index": 0, "embedding": [1.0, 0.0]}]})

    emb = LlamaCppEmbedding(BASE, "bge-m3", 2, 5, transport=_transport(handler))
    assert emb.embed(["a", "b"]) == [[1.0, 0.0], [0.0, 1.0]]


def test_embedding_dim_mismatch():
    handler = lambda r: httpx.Response(200, json={"data": [{"index": 0, "embedding": [1.0, 2.0, 3.0]}]})  # noqa: E731
    emb = LlamaCppEmbedding(BASE, "bge-m3", 1024, 5, transport=_transport(handler))
    with pytest.raises(AppError) as err:
        emb.embed(["a"])
    assert err.value.code == "EMBEDDING_DIM_MISMATCH"


def test_llm_chat_json_sends_schema_and_parses():
    import json as _json

    import httpx

    from app.providers.llm.base import ChatTurn
    from app.providers.llm.llamacpp import LlamaCppLLM

    seen = {}

    def handler(request):
        seen.update(_json.loads(request.content))
        return httpx.Response(200, json={"choices": [{"message": {"content": '{"tool": "get_my_meds"}'}}]})

    llm = LlamaCppLLM("http://x/v1", "medgemma", 5, transport=httpx.MockTransport(handler))
    schema = {"type": "object", "properties": {"tool": {"type": "string"}}}
    assert llm.chat_json("sys", [ChatTurn("user", "내 약")], schema) == {"tool": "get_my_meds"}
    assert seen["response_format"]["json_schema"]["schema"] == schema


def test_llm_chat_json_bad_json_returns_none():
    import httpx

    from app.providers.llm.base import ChatTurn
    from app.providers.llm.llamacpp import LlamaCppLLM

    def handler(request):
        return httpx.Response(200, json={"choices": [{"message": {"content": "도구는 get_my_meds"}}]})

    llm = LlamaCppLLM("http://x/v1", "medgemma", 5, transport=httpx.MockTransport(handler))
    assert llm.chat_json("sys", [ChatTurn("user", "내 약")], {}) is None


def test_embedding_sends_in_batches():
    # 문장이 많으면 16개씩 나눠 보내고, 결과는 입력 순서대로 합친다
    import json as _json

    import httpx

    from app.providers.embedding.llamacpp import LlamaCppEmbedding

    sizes = []

    def handler(request):
        texts = _json.loads(request.content)["input"]
        sizes.append(len(texts))
        data = [{"index": i, "embedding": [float(len(t))] * 4} for i, t in enumerate(texts)]
        return httpx.Response(200, json={"data": data})

    emb = LlamaCppEmbedding("http://x/v1", "bge-m3", 4, 5, transport=httpx.MockTransport(handler))
    texts = ["가" * (i % 5 + 1) for i in range(40)]
    vectors = emb.embed(texts)
    assert sizes == [16, 16, 8]
    assert [v[0] for v in vectors] == [float(len(t)) for t in texts]


def test_llm_chat_json_waits_longer_for_long_output():
    # 항목별 정리(800토큰)처럼 출력이 길면 설정 타임아웃(30초)보다 오래 기다린다. 짧은 답은 설정 그대로
    seen = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request.extensions["timeout"]["read"])
        return httpx.Response(200, json={"choices": [{"message": {"content": "{}"}}]})

    llm = LlamaCppLLM(BASE, "medgemma", 30, transport=_transport(handler))
    llm.chat_json("sys", [ChatTurn("user", "q")], {})
    llm.chat_json("sys", [ChatTurn("user", "q")], {}, max_tokens=800)
    assert seen == [30, 80]


def test_llm_chat_json_stream_sends_schema_and_yields_pieces():
    # 계획 JSON도 스키마를 강제한 채 조각으로 받는다 (화면에 AI의 생각을 실시간으로 보여 주려고)
    seen = {}
    pieces = ['{"thought": "', "약을 찾", '아볼게요"}']

    def handler(request):
        seen.update(json.loads(request.content))
        lines = [f"data: {json.dumps({'choices': [{'delta': {'content': p}}]}, ensure_ascii=False)}" for p in pieces]
        return httpx.Response(200, text="\n\n".join(lines + ["data: [DONE]"]) + "\n\n")

    llm = LlamaCppLLM(BASE, "medgemma", 5, transport=_transport(handler))
    schema = {"type": "object", "properties": {"thought": {"type": "string"}}}
    out = list(llm.chat_json_stream("sys", [ChatTurn("user", "약")], schema))
    assert out == pieces and json.loads("".join(out)) == {"thought": "약을 찾아볼게요"}
    assert seen["stream"] is True and seen["response_format"]["json_schema"]["schema"] == schema
