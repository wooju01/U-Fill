"""Surya 2.5 OCR (llama.cpp llama-server, OpenAI 호환 API) — 약 봉투 사진 분석(F05)용.

surya-ocr 패키지는 쓰지 않고 켜 둔 서버에 직접 요청한다 (패키지가 PaddleOCR과 huggingface-hub 버전이 충돌함).
요청 형식은 surya 패키지의 '사진 한 장 통째로 읽기'(full page)와 같다: 사진 + 학습 때 쓴 지시문 그대로.
서버는 8080 라우터의 surya 프리셋(models.jsonc, --special, --alias datalab-to/surya-ocr-2.5).
사진과 읽은 글자는 저장하지도, 로그에 남기지도 않는다.
"""

import base64
import html
import io
import json
import math
import re
from collections.abc import Callable

import httpx
from PIL import Image, UnidentifiedImageError

from app.core.exceptions import AppError
from app.providers.ocr.base import OcrProgress, OcrReading, OCRProvider

# surya 패키지의 HIGH_ACCURACY_BBOX_PROMPT. 모델이 학습한 문장이라 바꾸면 안 된다
PROMPT = (
    "OCR this image to HTML. Each block is a div with data-label and data-bbox "
    "(x0 y0 x1 y1, normalized 0-1000)."
)
# 약 봉투 LoRA 어댑터(models.jsonc의 qwen35-envelope)가 학습한 지시문. 학습한 문장 그대로라 바꾸면 안 된다.
# 실측(같은 사진 7장): Surya 지시문을 보내면 3장이 300초 시간 초과, 이 지시문은 22장 모두 오류 없음
ENVELOPE_LORA_MODEL = "qwen35-envelope"
ENVELOPE_LORA_PROMPT = (
    "약봉투 사진에 적힌 약을 한 줄에 하나씩 '약이름|1회량|하루 횟수|일수|복용 시점' 형식으로 적어줘. "
    "적혀 있지 않은 칸은 없음으로 적어줘"
)
# surya 패키지의 사진 한 장 읽기 최대 토큰 수 (SURYA_MAX_TOKENS_FULL_PAGE)
MAX_TOKENS = 12288

# 사진 크기: 폭이 이보다 작으면 키운다. 실측(폭 479px 봉투): 그대로는 거의 못 읽고, 1440px로 키우면 약 4개를 모두 읽음
MIN_WIDTH = 1440
# 못 찾은 약이 있을 때 다시 읽는 폭. 실측(폭 479px 봉투): 1440은 '액사딘캡슐'을 '역사던캡슐'로 읽고 2000은 맞게 읽음.
# 선명하게(UnsharpMask)만 하면 그대로 틀리거나 약이 빠져서 쓰지 않는다. 다른 이름은 오히려 틀리기도 해서 처음부터 2000으로 읽지는 않는다
LARGER_WIDTH = 2000
# surya 패키지의 scale_to_fit과 같은 상한(약 630만 화소)과 28px 칸 맞춤
_MAX_PIXELS = 3072 * 2048
_GRID = 28

# 응답에 섞여 오는 특수 토큰 (<|Text|>, <|214|>, <|im_end!>)
_SPECIAL = re.compile(r"<\|[^|<>]*[|!]>")
# 그림 태그: alt에 모델이 지어낸 설명이 들어 있어 통째로 버린다 ('약품사진 1: 레보프라이트정 백색의 원형 정제')
_IMG = re.compile(r"<img\b[^>]*>", re.IGNORECASE)
_CELL = re.compile(r"<t[dh]\b[^>]*>", re.IGNORECASE)
_LINE_BREAK = re.compile(r"<br\s*/?>|<tr\b[^>]*>|</(?:tr|p|div|h\d|li|table)>", re.IGNORECASE)
_TAG = re.compile(r"<[^>]+>")


def prepare_image(image: bytes, min_width: int = MIN_WIDTH) -> bytes:
    """사진을 Surya가 잘 읽는 크기로 맞춰 PNG로 돌려준다 (작으면 키우고, 너무 크면 줄임)."""
    try:
        img = Image.open(io.BytesIO(image))
        img.load()
    except (UnidentifiedImageError, OSError, ValueError) as exc:
        raise AppError("INVALID_IMAGE", "사진을 읽을 수 없습니다. JPG나 PNG 사진을 올려 주세요.", 400) from exc
    img = img.convert("RGB")
    width, height = img.size
    scale = 1.0
    if width < min_width:
        scale = min_width / width
    if (width * scale) * (height * scale) > _MAX_PIXELS:
        scale = (_MAX_PIXELS / (width * height)) ** 0.5
    size = (max(_GRID, round(width * scale / _GRID) * _GRID), max(_GRID, round(height * scale / _GRID) * _GRID))
    if size != img.size:
        img = img.resize(size, Image.LANCZOS)
    buf = io.BytesIO()
    img.save(buf, format="PNG", compress_level=1)
    return buf.getvalue()


def html_to_lines(text: str) -> list[str]:
    """Surya의 HTML 답을 글자 줄로 바꾼다. 표의 한 줄 안에서 칸 사이는 ' | '로 잇는다."""
    text = _SPECIAL.sub("\n", text)
    text = _IMG.sub("", text)
    text = _LINE_BREAK.sub("\n", text)
    text = _CELL.sub(" | ", text)
    text = html.unescape(_TAG.sub("", text))
    lines = []
    for line in text.splitlines():
        line = re.sub(r"\s+", " ", line)
        line = re.sub(r"^(?:\s*\|\s*)+|(?:\s*\|\s*)+$", "", line).strip()  # 빈 칸 때문에 앞뒤에 남은 '|'
        if line:
            lines.append(line)
    return lines


class SuryaOCR(OCRProvider):
    def __init__(
        self, base_url: str, model: str, timeout: float, transport: httpx.BaseTransport | None = None
    ) -> None:
        self.base_url = base_url.rstrip("/")  # OCR_BASE_URL
        self.model = model  # OCR_MODEL — 서버의 --alias
        # 지시문만 모델에 맞춘다. 사진 크기 맞춤과 약 이름·복용방법 뽑기는 모델과 상관없이 같다 (사용자 결정)
        self.prompt = ENVELOPE_LORA_PROMPT if model == ENVELOPE_LORA_MODEL else PROMPT
        self.timeout = timeout
        self.transport = transport  # 테스트용 가짜 응답

    def extract_lines(self, image: bytes) -> list[str]:
        return self.read(image).lines

    def read_larger(self, image: bytes, on_start: Callable[[], None] | None = None) -> OcrReading | None:
        larger = prepare_image(image, LARGER_WIDTH)
        # 원래 큰 사진은 크기가 그대로라 다시 읽어도 같은 결과다
        if larger == prepare_image(image):
            return None
        if on_start:
            on_start()
        return self._read_png(larger, None)

    def read(self, image: bytes, on_progress: OcrProgress | None = None) -> OcrReading:
        """사진을 읽는다. on_progress가 있으면 답을 조금씩 받으며(stream) 읽은 줄 수를 알린다 (사용자 결정: 진행 상황 표시).

        읽은 글자 내용은 알리지 않는다 — 다 읽기 전에는 개인정보 줄을 가릴 수 없어서 (사용자 결정).
        """
        return self._read_png(prepare_image(image), on_progress)

    def _read_png(self, image: bytes, on_progress: OcrProgress | None) -> OcrReading:
        png = base64.b64encode(image).decode("ascii")
        payload = {
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "temperature": 0,  # surya 기본값. 매번 같은 결과
            "top_p": 1,
            # 글자 조각마다 확신 점수를 받는다. 흐린 글자를 지어내 읽은 약 이름을 '읽을 수 없음'으로 가리려고 (사용자 결정)
            "logprobs": True,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {"type": "image_url", "image_url": {"url": f"data:image/png;base64,{png}"}},
                        {"type": "text", "text": self.prompt},
                    ],
                }
            ],
        }
        url = f"{self.base_url}/chat/completions"
        try:
            with httpx.Client(timeout=self.timeout, transport=self.transport) as client:
                if on_progress is None:
                    return self._answer(client.post(url, json=payload))
                on_progress("read", None)
                with client.stream("POST", url, json={**payload, "stream": True}) as res:
                    return self._stream_answer(res, on_progress)
        except httpx.TimeoutException as exc:
            raise AppError(
                "OCR_TIMEOUT", "사진 분석이 너무 오래 걸립니다. 잠시 후 다시 시도하세요.", 504,
                {"timeout_seconds": self.timeout},
            ) from exc
        except httpx.HTTPError as exc:
            raise AppError(
                "OCR_UNAVAILABLE",
                "OCR 서버에 연결할 수 없습니다. llama 라우터(8080)가 켜져 있는지 확인하세요.",
                503, {"url": url},
            ) from exc

    @staticmethod
    def _answer(res: httpx.Response) -> OcrReading:
        """한 번에 받은 답."""
        _check_status(res)
        try:
            choice = res.json()["choices"][0]
            content = choice["message"]["content"] or ""
        except (ValueError, KeyError, IndexError, TypeError) as exc:
            raise AppError("OCR_BAD_RESPONSE", "OCR 서버 응답을 읽을 수 없습니다.", 502) from exc
        return OcrReading(lines=html_to_lines(content), tokens=_tokens(choice, content))

    @staticmethod
    def _stream_answer(res: httpx.Response, on_progress: OcrProgress) -> OcrReading:
        """조금씩 받은 답('data: {...}' 줄). 글자 조각과 확신 점수를 모으고, 읽은 줄 수가 늘 때마다 알린다."""
        if res.status_code >= 400:
            res.read()
        _check_status(res)
        content = ""
        items: list[dict] = []
        count = 0
        try:
            for line in res.iter_lines():
                # 답을 보내기 시작한 뒤(200)에 난 오류는 'error: {...}' 줄이나 "error"가 든 data 줄로 온다.
                # 건너뛰면 읽은 글자 0줄로 끝나 '찾은 약 0개'로 보였다 (실측: GPU 오류 ErrorDeviceLost)
                if line.startswith("error: "):
                    _raise_stream_error(json.loads(line[len("error: "):]))
                if not line.startswith("data: "):
                    continue
                data = line[len("data: "):].strip()
                if data == "[DONE]":
                    break
                chunk = json.loads(data)
                if "error" in chunk:
                    _raise_stream_error(chunk)
                choices = chunk.get("choices") or []
                if not choices:
                    continue
                piece = (choices[0].get("delta") or {}).get("content") or ""
                items.extend((choices[0].get("logprobs") or {}).get("content") or [])
                if piece:
                    content += piece
                    # 줄이 덜 끝난 동안 잠깐 줄어들 수 있어(실측: 40 → 39 → 40) 늘어날 때만 알린다
                    lines = len(html_to_lines(content))
                    if lines > count:
                        count = lines
                        on_progress("lines", count)
        except (ValueError, AttributeError, TypeError) as exc:
            raise AppError("OCR_BAD_RESPONSE", "OCR 서버 응답을 읽을 수 없습니다.", 502) from exc
        return OcrReading(lines=html_to_lines(content), tokens=_tokens({"logprobs": {"content": items}}, content))


SERVER_MESSAGE_LIMIT = 300


def _server_message(body: object) -> str | None:
    """OCR 서버 오류 본문({"error": {"message"}} 또는 {"message"})에서 오류 문장만 꺼낸다.

    본문 전체는 넣지 않는다 — 읽은 글자가 섞여 있을 수 있어서. 화면에 작은 글씨로 보여 준다 (사용자 결정).
    """
    if not isinstance(body, dict):
        return None
    error = body.get("error", body)
    message = error.get("message") if isinstance(error, dict) else error
    if not isinstance(message, str) or not message.strip():
        return None
    return message.strip()[:SERVER_MESSAGE_LIMIT]


def _raise_stream_error(body: object) -> None:
    details: dict = {"status": 200}
    if message := _server_message(body):
        details["server_message"] = message
    raise AppError("OCR_ERROR", "OCR 서버가 오류를 돌려줬습니다.", 502, details)


def _check_status(res: httpx.Response) -> None:
    if res.status_code >= 400:
        details: dict = {"status": res.status_code}
        try:
            message = _server_message(res.json())
        except ValueError:
            message = None
        if message:
            details["server_message"] = message
        raise AppError("OCR_ERROR", "OCR 서버가 오류를 돌려줬습니다.", 502, details)


def _tokens(choice: dict, content: str) -> tuple[tuple[str, float], ...]:
    """응답의 글자 조각별 확신 점수. 없거나 이어 붙인 글자가 답과 다르면 비운다 (점수 검사를 하지 않음)."""
    try:
        items = (choice.get("logprobs") or {}).get("content") or []
        tokens = tuple((t["token"], math.exp(t["logprob"])) for t in items)
    except (AttributeError, KeyError, TypeError, ValueError, OverflowError):
        return ()
    return tokens if "".join(t for t, _ in tokens) == content else ()
