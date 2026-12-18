"""Qwen2.5-VL 3B (llama.cpp 라우터, OpenAI 호환 API)로 알약 사진의 각인·모양·색·분할선·제형을 읽는다.

모델은 약 이름을 직접 물으면 지어내서(실측 3장 모두: 'MOPC'·'아르테미스'·'토니'), 보이는 생김새만 JSON으로 받고
(값은 영어로 고르게 하고 식약처 한국어 이름으로 바꿈) 약 이름은 식약처 낱알식별 정보에서 코드가 찾는다. 출력 모양은 JSON 스키마로 강제한다 (llama-server 문법 샘플링).
사진은 긴 쪽 1024px로 줄여 보낸다 (실측 시험 크기, CPU에서 한 장 약 90초). 사진은 저장하지도, 로그에 남기지도 않는다.
"""

import base64
import io
import json

import httpx
from PIL import Image, ImageOps, UnidentifiedImageError

from app.core.exceptions import AppError
from app.prompts.pill import PILL_LOOK, pill_look_schema
from app.providers.vision.base import VisionProvider
from app.rules.pill_match import EN_COLORS, EN_FORMS, EN_LINES, EN_SHAPES
from app.schemas.pill import PillLook

# 사진 긴 쪽 (실측 시험과 같은 크기)
LONG_SIDE = 1024
MAX_TOKENS = 200


def prepare_image(image: bytes) -> bytes:
    """사진을 긴 쪽 1024px JPEG로 맞춘다 (휴대폰 사진의 회전 정보도 반영)."""
    try:
        img = Image.open(io.BytesIO(image))
        img.load()
    except (UnidentifiedImageError, OSError, ValueError) as exc:
        raise AppError("INVALID_IMAGE", "사진을 읽을 수 없습니다. JPG나 PNG 사진을 올려 주세요.", 400) from exc
    img = ImageOps.exif_transpose(img).convert("RGB")
    img.thumbnail((LONG_SIDE, LONG_SIDE))
    out = io.BytesIO()
    img.save(out, format="JPEG", quality=90)
    return out.getvalue()


def to_look(data: dict) -> PillLook:
    """모델 답(영어 값 JSON) → PillLook(식약처 한국어 이름). 정해진 값 밖의 글은 버린다."""
    def pick(value: object, table: dict[str, str]) -> str:
        return table.get(value, "") if isinstance(value, str) else ""

    colors = data.get("colors") if isinstance(data.get("colors"), list) else []
    colors = [EN_COLORS[c] for c in colors if isinstance(c, str) and c in EN_COLORS][:2]
    imprint = data.get("imprint") if isinstance(data.get("imprint"), str) else ""
    form = pick(data.get("form"), EN_FORMS)
    return PillLook(
        imprint=imprint.strip()[:40],
        shape=pick(data.get("shape"), EN_SHAPES),
        color=", ".join(dict.fromkeys(colors)),
        line=pick(data.get("score_line"), EN_LINES),
        form=form,
    )


class QwenVision(VisionProvider):
    def __init__(self, base_url: str, model: str, timeout: float, transport: httpx.BaseTransport | None = None) -> None:
        self.base_url = base_url.rstrip("/")
        self.model = model  # models.jsonc의 qwen-vl 묶음 이름
        self.timeout = timeout
        self.transport = transport  # 테스트용 가짜 응답

    def read_pill(self, image: bytes) -> PillLook:
        jpeg = base64.b64encode(prepare_image(image)).decode("ascii")
        payload = {
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "temperature": 0,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {"type": "image_url", "image_url": {"url": f"data:image/jpeg;base64,{jpeg}"}},
                        {"type": "text", "text": PILL_LOOK},
                    ],
                }
            ],
            "response_format": {"type": "json_schema", "json_schema": {"name": "pill_look", "schema": pill_look_schema()}},
        }
        url = f"{self.base_url}/chat/completions"
        try:
            with httpx.Client(timeout=self.timeout, transport=self.transport) as client:
                res = client.post(url, json=payload)
        except httpx.TimeoutException as exc:
            raise AppError(
                "VISION_TIMEOUT", "알약 사진 분석이 너무 오래 걸립니다. 잠시 후 다시 시도하세요.", 504,
                {"timeout_seconds": self.timeout},
            ) from exc
        except httpx.HTTPError as exc:
            raise AppError(
                "VISION_UNAVAILABLE", "알약 사진을 읽는 AI 서버에 연결할 수 없습니다. llama 라우터(8080)가 켜져 있는지 확인하세요.",
                503, {"url": url},
            ) from exc
        if res.status_code != 200:
            raise AppError("VISION_ERROR", "알약 사진을 읽는 AI 서버가 오류를 돌려줬습니다.", 502, {"http_status": res.status_code})
        try:
            data = json.loads(res.json()["choices"][0]["message"]["content"])
        except (KeyError, IndexError, TypeError, ValueError) as exc:
            raise AppError("VISION_BAD_RESPONSE", "알약 사진 분석 결과를 읽을 수 없습니다.", 502) from exc
        if not isinstance(data, dict):
            raise AppError("VISION_BAD_RESPONSE", "알약 사진 분석 결과를 읽을 수 없습니다.", 502)
        return to_look(data)
