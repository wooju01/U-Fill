"""llama.cpp 라우터(OpenAI 호환 API)로 알약 사진을 읽는다. Qwen3.5-4B(`qwen35`) 하나가 겉모습과 각인을 따로 묻고 답한다
(사용자 결정 2026-12-24 — 12-23에 MedGemma 2 E4B로 바꿨다가 되돌림. 더 전엔 각인을 olmOCR-2 7B가 읽었음).

MedGemma 2 E4B(같은 31조각)는 각인은 같은 점수였지만 겉모습이 더 틀렸음(색 22/31 — 검정을 회색·노랑을 하양으로, 모양 27/31·제형 28/31).

실측(세운 31조각): 각인 있는 22조각 중 정답 16·일부 1·틀린 글자 5(흐린 오로친 'OST'를 '05'·'89' 등으로), 각인 없는 7조각은 모두 빈칸.
olmOCR이 못 읽던 아진팜정 'F7'·'RM'·펜잘 'PENZAL ER'·맥시부펜 'MXD'를 읽음. 틀린 글자가 나올 수 있어 화면이 사용자 확인을 받는다.
못 읽은 각인을 4배로 키워 다시 읽기는 하지 않는다 — Qwen3.5는 키우면 각인 없는 알약에 'SANTH'를 지어내고 'F7'을 'F1'로 읽음(실측).
모델이 하나라 겉모습 → 각인 사이에 모델을 바꿔 올리지 않는다.
약 이름은 묻지 않고(지어냄) 식약처 낱알식별 정보에서 코드가 찾는다. 출력 모양은 JSON 스키마로 강제하고 temperature 0, 생각(thinking)은 끈다.
사진은 긴 쪽 1024px로 맞추고, 어두우면 밝기만 올린다 (rules/pill_match.light_plan). 저장하지도, 로그에 남기지도 않는다.
기울어진 알약은 화면이 그린 모양의 기울기만큼 세워서 보낸다(turned). 세운 알약은 글자가 거꾸로일 수 있어, 못 읽었으면 뒤집어(180도) 한 번 더 읽는다.
"""

import base64
import io
import json

import httpx
from PIL import Image, ImageDraw, ImageOps, ImageStat, UnidentifiedImageError

from app.core.exceptions import AppError
from app.prompts.pill import PILL_IMPRINT, PILL_LOOK, pill_imprint_schema, pill_look_schema
from app.providers.vision.base import VisionProvider
from app.rules.pill_match import EN_COLORS, EN_FORMS, EN_LINES, EN_SHAPES, light_plan
from app.schemas.pill import PillLook

# 사진 긴 쪽 (실측 시험과 같은 크기)
LONG_SIDE = 1024
MAX_TOKENS = 200


def _open(image: bytes) -> Image.Image:
    try:
        img = Image.open(io.BytesIO(image))
        img.load()
    except (UnidentifiedImageError, OSError, ValueError) as exc:
        raise AppError("INVALID_IMAGE", "사진을 읽을 수 없습니다. JPG나 PNG 사진을 올려 주세요.", 400) from exc
    return ImageOps.exif_transpose(img).convert("RGB")


def brightness(img: Image.Image) -> tuple[float, float]:
    """(밝기 상위 5% 값, 알약 바깥 — 가운데 타원 밖 — 밝기의 가운데 값). 0~255."""
    gray = img.convert("L")
    hist = gray.histogram()
    total, seen, bright95 = sum(hist), 0, 0
    for value, count in enumerate(hist):
        seen += count
        if seen >= total * 0.95:
            bright95 = value
            break
    w, h = gray.size
    mask = Image.new("L", (w, h), 255)
    # 가운데 타원(알약 자리)은 빼고 바깥만 본다
    ImageDraw.Draw(mask).ellipse((0, 0, w - 1, h - 1), fill=0)
    edge = ImageStat.Stat(gray, mask).median[0] if mask.getbbox() else bright95
    return float(bright95), float(edge)


def _brighten(img: Image.Image, gain: float) -> Image.Image:
    """빛을 gain배로 (감마 2.2로 풀어 곱하고 다시 감음). 대비·색은 바꾸지 않는다."""
    table = [min(255, round(((v / 255) ** 2.2 * gain) ** (1 / 2.2) * 255)) for v in range(256)]
    return img.point(table * 3)


def prepare_image(image: bytes) -> tuple[bytes, bool]:
    """(긴 쪽 1024px JPEG, 밝기를 올렸는지). 휴대폰 사진의 회전 정보도 반영한다. 너무 어두우면 다시 찍어 달라고 한다."""
    img = _open(image)
    action, gain = light_plan(*brightness(img))
    if action == "too_dark":
        raise AppError("PHOTO_TOO_DARK", "사진이 너무 어두워요. 밝은 곳에서 다시 찍어 주세요.", 422)
    if action == "brighten":
        img = _brighten(img, gain)
    img.thumbnail((LONG_SIDE, LONG_SIDE))
    out = io.BytesIO()
    img.save(out, format="JPEG", quality=90)
    return out.getvalue(), action == "brighten"


def flip_image(image: bytes) -> bytes:
    """사진을 180도 돌린 JPEG (세운 알약의 글자가 거꾸로일 때)."""
    out = io.BytesIO()
    _open(image).rotate(180).save(out, format="JPEG", quality=95)
    return out.getvalue()


def to_look(data: dict) -> PillLook:
    """겉모습 답(영어 값 JSON) → PillLook(식약처 한국어 이름). 정해진 값 밖의 글은 버리고, 각인 칸은 늘 비운다."""
    def pick(value: object, table: dict[str, str]) -> str:
        return table.get(value, "") if isinstance(value, str) else ""

    colors = data.get("colors") if isinstance(data.get("colors"), list) else []
    colors = [EN_COLORS[c] for c in colors if isinstance(c, str) and c in EN_COLORS][:2]
    return PillLook(
        shape=pick(data.get("shape"), EN_SHAPES),
        color=", ".join(dict.fromkeys(colors)),
        line=pick(data.get("score_line"), EN_LINES),
        form=pick(data.get("form"), EN_FORMS),
    )


def to_imprint(data: dict) -> str:
    """각인 답 JSON → 각인 글자 (다른 칸은 버린다)."""
    imprint = data.get("imprint")
    return imprint.strip()[:40] if isinstance(imprint, str) else ""


class LlamaVision(VisionProvider):
    def __init__(
        self, base_url: str, model: str, timeout: float, transport: httpx.BaseTransport | None = None,
    ) -> None:
        self.base_url = base_url.rstrip("/")
        self.model = model  # models.jsonc의 qwen35 묶음 이름
        self.timeout = timeout
        self.transport = transport  # 테스트용 가짜 응답

    def read_look(self, image: bytes) -> tuple[PillLook, bool]:
        jpeg, brightened = prepare_image(image)
        return to_look(self._ask(jpeg, PILL_LOOK, pill_look_schema(), "겉모습")), brightened

    def read_imprint(self, image: bytes, turned: bool = False) -> str:
        jpeg, _ = prepare_image(image)
        text = to_imprint(self._ask(jpeg, PILL_IMPRINT, pill_imprint_schema(), "각인"))
        if text or not turned:
            return text
        # 화면이 세운 알약: 위아래는 모르므로 뒤집어 한 번 더
        jpeg, _ = prepare_image(flip_image(image))
        return to_imprint(self._ask(jpeg, PILL_IMPRINT, pill_imprint_schema(), "각인 뒤집어 읽기"))

    def _ask(self, jpeg: bytes, prompt: str, schema: dict, what: str) -> dict:
        model = self.model
        payload = {
            "model": model,
            "max_tokens": MAX_TOKENS,
            "temperature": 0,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64," + base64.b64encode(jpeg).decode("ascii")}},
                        {"type": "text", "text": prompt},
                    ],
                }
            ],
            "response_format": {"type": "json_schema", "json_schema": {"name": "pill", "schema": schema}},
            # 생각(thinking)은 끈다 (생각하면 느리고 JSON 한도를 넘김)
            "chat_template_kwargs": {"enable_thinking": False},
        }
        url = f"{self.base_url}/chat/completions"
        details = {"stage": what, "model": model}
        try:
            with httpx.Client(timeout=self.timeout, transport=self.transport) as client:
                res = client.post(url, json=payload)
        except httpx.TimeoutException as exc:
            raise AppError(
                "VISION_TIMEOUT", f"알약 {what}을 읽는 데 너무 오래 걸립니다. 잠시 후 다시 시도하세요.", 504,
                {**details, "timeout_seconds": self.timeout},
            ) from exc
        except httpx.HTTPError as exc:
            raise AppError(
                "VISION_UNAVAILABLE", "알약 사진을 읽는 AI 서버에 연결할 수 없습니다. llama 라우터(8080)가 켜져 있는지 확인하세요.",
                503, {**details, "url": url},
            ) from exc
        if res.status_code != 200:
            raise AppError(
                "VISION_ERROR", f"알약 {what}을 읽는 AI 서버가 오류를 돌려줬습니다.", 502, {**details, "http_status": res.status_code},
            )
        try:
            data = json.loads(res.json()["choices"][0]["message"]["content"])
        except (KeyError, IndexError, TypeError, ValueError) as exc:
            raise AppError("VISION_BAD_RESPONSE", f"알약 {what} 분석 결과를 읽을 수 없습니다.", 502, details) from exc
        if not isinstance(data, dict):
            raise AppError("VISION_BAD_RESPONSE", f"알약 {what} 분석 결과를 읽을 수 없습니다.", 502, details)
        return data
