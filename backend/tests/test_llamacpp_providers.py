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


# ── 오류 세분화: 시간 초과를 이유별로 나누고 단계·모델·상황을 메시지에 붙인다 ──


def _router(models_status: str | None = None, health: bool = True, chat=None):
    """가짜 llama 라우터: /health, /models(모델 상태), /v1/chat/completions(chat 함수)."""

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/health":
            if not health:
                raise httpx.ConnectError("down", request=request)
            return httpx.Response(200, json={"status": "ok"})
        if path == "/models":
            data = [] if models_status is None else [{"id": "medgemma", "status": {"value": models_status}}]
            return httpx.Response(200, json={"data": data})
        return chat(request)

    return _transport(handler)


def _read_timeout(request: httpx.Request) -> httpx.Response:
    raise httpx.ReadTimeout("slow", request=request)


def test_timeout_while_model_loading_is_llm_loading():
    llm = LlamaCppLLM("http://llm.test/v1", "medgemma", 5, transport=_router("loading", chat=_read_timeout))
    with pytest.raises(AppError) as err:
        list(llm.chat_stream("시스템", [ChatTurn("user", "질문")]))
    assert err.value.code == "LLM_LOADING"
    assert "medgemma" in err.value.message and err.value.details["note"] == "모델 준비 중"


def test_stream_timeout_before_first_token_is_slow_start():
    llm = LlamaCppLLM("http://llm.test/v1", "medgemma", 5, transport=_router("loaded", chat=_read_timeout))
    with pytest.raises(AppError) as err:
        list(llm.chat_stream("시스템", [ChatTurn("user", "질문")]))
    assert err.value.code == "LLM_SLOW_START"
    assert err.value.details["received_chars"] == 0
    assert err.value.message.endswith("(medgemma · 5초 동안 첫 글자 없음)")


class _StallingStream(httpx.SyncByteStream):
    """조각 하나를 보낸 뒤 멈추는(읽기 시간 초과) 스트림."""

    def __init__(self, request: httpx.Request, error: Exception) -> None:
        self.request, self.error = request, error

    def __iter__(self):
        yield ('data: {"choices":[{"delta":{"content":"안녕하세요"}}]}\n\n').encode()
        raise self.error


def test_stream_timeout_after_tokens_is_stalled():
    def chat(request):
        return httpx.Response(200, stream=_StallingStream(request, httpx.ReadTimeout("stall", request=request)))

    llm = LlamaCppLLM("http://llm.test/v1", "medgemma", 5, transport=_router("loaded", chat=chat))
    pieces = []
    with pytest.raises(AppError) as err:
        for p in llm.chat_stream("시스템", [ChatTurn("user", "질문")]):
            pieces.append(p)
    assert pieces == ["안녕하세요"]
    assert err.value.code == "LLM_STALLED" and err.value.details["received_chars"] == 5


def test_connection_dropped_mid_stream_with_server_down_is_crashed():
    def chat(request):
        return httpx.Response(200, stream=_StallingStream(request, httpx.RemoteProtocolError("closed", request=request)))

    llm = LlamaCppLLM("http://llm.test/v1", "medgemma", 5, transport=_router("loaded", health=False, chat=chat))
    with pytest.raises(AppError) as err:
        list(llm.chat_stream("시스템", [ChatTurn("user", "질문")]))
    assert err.value.code == "LLM_CRASHED" and "꺼졌어요" in err.value.message


def test_context_overflow_400_is_context_full():
    chat = lambda r: httpx.Response(400, json={"error": {"message": "the request exceeds the available context size"}})
    llm = LlamaCppLLM("http://llm.test/v1", "medgemma", 5, transport=_router("loaded", chat=chat))
    with pytest.raises(AppError) as err:
        llm.generate("시스템", "질문")
    assert err.value.code == "LLM_CONTEXT_FULL"


def test_error_stage_adds_stage_once_and_keeps_inner():
    from app.core.exceptions import add_context, error_stage

    exc = add_context(AppError("LLM_SLOW_START", "느려요.", 504, {"url": "u"}), model="medgemma", note="30초 동안 첫 글자 없음")
    with pytest.raises(AppError) as err:
        with error_stage("답변 쓰기"):
            with error_stage("2단계 계획"):
                raise exc
    assert err.value.details["stage"] == "2단계 계획"
    assert err.value.message == "느려요. (2단계 계획 · medgemma · 30초 동안 첫 글자 없음)"


def test_llm_think_budget_turns_on_thinking_only_for_answer_stream():
    # 생각 예산이 있으면 답 쓰기 요청에 생각을 켜고, 생각 글(reasoning_content)과 답(content)을 나눠 돌려준다
    seen = {}
    deltas = [{"reasoning_content": "Think "}, {"reasoning_content": "briefly."}, {"content": "타이레놀은 "}, {"content": "진통제예요."}]

    def handler(request):
        seen.update(json.loads(request.content))
        lines = [f"data: {json.dumps({'choices': [{'delta': d}]}, ensure_ascii=False)}" for d in deltas]
        return httpx.Response(200, text="\n\n".join(lines + ["data: [DONE]"]) + "\n\n")

    llm = LlamaCppLLM(BASE, "medgemma2", 5, max_tokens=512, transport=_transport(handler), think_budget=384)
    parts = list(llm.chat_stream_parts("시스템", [ChatTurn("user", "질문")]))
    assert parts == [("reasoning", "Think "), ("reasoning", "briefly."), ("answer", "타이레놀은 "), ("answer", "진통제예요.")]
    assert seen["chat_template_kwargs"] == {"enable_thinking": True}
    assert seen["thinking_budget_tokens"] == 384
    # 답 한도는 생각과 따로 남긴다
    assert seen["max_tokens"] == 512 + 384

    # think=False(인사 등)면 생각을 켜지 않는다
    seen.clear()
    list(llm.chat_stream_parts("시스템", [ChatTurn("user", "질문")], think=False))
    assert "chat_template_kwargs" not in seen and seen["max_tokens"] == 512


def test_llm_without_think_budget_streams_answer_only():
    def handler(request):
        body = json.loads(request.content)
        assert "chat_template_kwargs" not in body
        line = f"data: {json.dumps({'choices': [{'delta': {'content': '답'}}]}, ensure_ascii=False)}"
        return httpx.Response(200, text=line + "\n\ndata: [DONE]\n\n")

    llm = LlamaCppLLM(BASE, "medgemma", 5, transport=_transport(handler))
    assert list(llm.chat_stream_parts("시스템", [ChatTurn("user", "질문")])) == [("answer", "답")]


def test_llm_overview_think_budget_thinks_before_filling_cells():
    # 칸 채우기 생각 예산이 있으면 JSON 요청에도 생각을 켜고, 생각 글과 칸 JSON을 나눠 돌려준다 (실측 E4B: 몰래 생각해 칸 0자)
    seen = {}
    deltas = [{"reasoning_content": "Plan cells."}, {"content": '{"efficacy": '}, {"content": '["진통"]}'}]

    def handler(request):
        seen.update(json.loads(request.content))
        lines = [f"data: {json.dumps({'choices': [{'delta': d}]}, ensure_ascii=False)}" for d in deltas]
        return httpx.Response(200, text="\n\n".join(lines + ["data: [DONE]"]) + "\n\n")

    llm = LlamaCppLLM(BASE, "medgemma2", 5, transport=_transport(handler), overview_think_budget=1024)
    parts = list(llm.chat_json_stream_parts("시스템", [ChatTurn("user", "칸")], {"type": "object"}, max_tokens=800))
    assert parts == [("reasoning", "Plan cells."), ("answer", '{"efficacy": '), ("answer", '["진통"]}')]
    assert seen["chat_template_kwargs"] == {"enable_thinking": True}
    assert seen["thinking_budget_tokens"] == 1024
    assert seen["max_tokens"] == 800 + 1024  # 칸 한도는 생각과 따로 남긴다
    assert seen["response_format"]["type"] == "json_schema"


def test_llm_without_overview_think_budget_fills_cells_without_thinking():
    def handler(request):
        body = json.loads(request.content)
        # 답 쓰기 예산만 있으면 칸 채우기에는 생각하지 않는다 — 생각하는 모델은 예산 0으로 바로 JSON을 쓰게 한다 (2026-12-22)
        assert body["thinking_budget_tokens"] == 0 and body["max_tokens"] == 800
        line = f"data: {json.dumps({'choices': [{'delta': {'content': '{}'}}]}, ensure_ascii=False)}"
        return httpx.Response(200, text=line + "\n\ndata: [DONE]\n\n")

    llm = LlamaCppLLM(BASE, "medgemma", 5, transport=_transport(handler), think_budget=384)
    assert list(llm.chat_json_stream_parts("시스템", [ChatTurn("user", "칸")], {"type": "object"}, max_tokens=800)) == [("answer", "{}")]


def test_llm_json_of_thinking_model_writes_json_without_thinking():
    # 생각하는 모델(think_budget > 0)은 계획 JSON에 생각 예산 0을 준다 — 몰래 생각해 192토큰 한도를 다 쓰고 JSON이 잘렸음(2026-12-22 실측)
    seen = {}

    def handler(request):
        seen.update(json.loads(request.content))
        return httpx.Response(200, json={"choices": [{"message": {"content": '{"action": "answer"}'}}]})

    llm = LlamaCppLLM(BASE, "medgemma2", 5, transport=_transport(handler), think_budget=128)
    assert llm.chat_json("시스템", [ChatTurn("user", "질문")], {"type": "object"}) == {"action": "answer"}
    assert seen["chat_template_kwargs"] == {"enable_thinking": True} and seen["thinking_budget_tokens"] == 0

    # 생각하지 않는 모델은 그대로
    seen.clear()
    plain = LlamaCppLLM(BASE, "medgemma", 5, transport=_transport(handler))
    plain.chat_json("시스템", [ChatTurn("user", "질문")], {"type": "object"})
    assert "chat_template_kwargs" not in seen


def test_llm_json_think_gives_budget_only_to_thinking_model():
    # (2026-12-23) 증상 질문 정리는 JSON 전에 짧게 생각한다 — 생각을 끄면 '명치 쓰림'처럼 사용자 말을 그대로 옮겼음
    seen = {}

    def handler(request):
        seen.update(json.loads(request.content))
        return httpx.Response(200, json={"choices": [{"message": {"content": '{"kind": "symptom"}'}}]})

    llm = LlamaCppLLM(BASE, "medgemma2", 5, transport=_transport(handler), think_budget=256)
    assert llm.chat_json_think("시스템", [ChatTurn("user", "질문")], {"type": "object"}, 128) == {"kind": "symptom"}
    assert seen["thinking_budget_tokens"] == 128 and seen["max_tokens"] == 192 + 128

    # 생각하지 않는 모델은 바로 JSON (예산 0)
    seen.clear()
    plain = LlamaCppLLM(BASE, "medgemma", 5, transport=_transport(handler))
    plain.chat_json_think("시스템", [ChatTurn("user", "질문")], {"type": "object"}, 128)
    assert seen["thinking_budget_tokens"] == 0


def test_llm_json_plan_turns_on_adapter_only_when_asked():
    # (2026-12-29, 시험) 질문 정리 LoRA: QUESTION_PLAN_LORA면 질문 정리 요청에만 어댑터 0번을 켜고 생각 0
    seen = {}

    def handler(request):
        seen.update(json.loads(request.content))
        return httpx.Response(200, json={"choices": [{"message": {"content": '{"kind": "symptom"}'}}]})

    tuned = LlamaCppLLM(BASE, "medgemma2", 5, transport=_transport(handler), think_budget=256, plan_lora=True)
    assert tuned.chat_json_plan("시스템", [ChatTurn("user", "질문")], {"type": "object"}, 128) == {"kind": "symptom"}
    assert seen["lora"] == [{"id": 0, "scale": 1.0}] and seen["thinking_budget_tokens"] == 0
    # (2026-12-30) 어댑터 요청은 형식 강제 없이 보낸다 — 형식 강제 + 배율 1에서 새 어댑터가 '<unused…>'로 무너졌음
    assert "response_format" not in seen

    # 다른 JSON 요청(계획 등)에는 어댑터 꺼짐(scale 0)을 적어 보낸다
    seen.clear()
    tuned.chat_json("시스템", [ChatTurn("user", "질문")], {"type": "object"})
    assert seen["lora"] == [{"id": 0, "scale": 0.0}]
    # 답 쓰기에도 꺼짐을 적는다 (적지 않으면 라우터가 어댑터를 켠 채로 씀 — 2026-12-29 실측)
    seen.clear()
    tuned.chat("시스템", [ChatTurn("user", "질문")])
    assert seen["lora"] == [{"id": 0, "scale": 0.0}]

    # 끄면 예전처럼 생각 128
    seen.clear()
    base = LlamaCppLLM(BASE, "medgemma2", 5, transport=_transport(handler), think_budget=256)
    base.chat_json_plan("시스템", [ChatTurn("user", "질문")], {"type": "object"}, 128)
    assert "lora" not in seen and seen["thinking_budget_tokens"] == 128
    assert "response_format" in seen  # 어댑터를 끄면 형식 강제 그대로


def test_llm_json_plan_reads_json_without_schema():
    # 형식 강제 없이 받으므로 앞뒤에 다른 글이 붙어도 첫 JSON 객체를 읽고, 못 읽으면 None
    reply = {}

    def handler(request):
        return httpx.Response(200, json={"choices": [{"message": {"content": reply["text"]}}]})

    tuned = LlamaCppLLM(BASE, "medgemma2", 5, transport=_transport(handler), think_budget=256, plan_lora=True)
    ask = lambda: tuned.chat_json_plan("시스템", [ChatTurn("user", "질문")], {"type": "object"}, 128)  # noqa: E731
    reply["text"] = '<|channel>thought<channel|>{\n  "kind": "symptom",\n  "keywords": "두통"\n}'
    assert ask() == {"kind": "symptom", "keywords": "두통"}
    reply["text"] = '```json\n{"kind": "food"}\n```'
    assert ask() == {"kind": "food"}
    reply["text"] = '{"kind": "symptom", "keywords": "두'  # 잘린 답
    assert ask() is None
    reply["text"] = "모르겠어요"
    assert ask() is None


def test_json_object():
    from app.providers.llm.llamacpp import json_object

    assert json_object('앞 {"a": 1} 뒤 {"b": 2}') == {"a": 1}
    assert json_object('{깨짐 {"a": {"b": 1}}') == {"a": {"b": 1}}
    assert json_object("[1, 2]") is None and json_object(None) is None
