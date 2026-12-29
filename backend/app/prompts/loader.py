"""opencode식 .jsonc 모델 묶음 읽기. <모델>.py 대신 저장소 맨 위 models.jsonc 하나에 여러 모델을 둔다.

jsonc = JSON + `//`·`/**/` 주석 + 꼬리 쉼표. 표준 라이브러리만으로 읽는다.
한 파일에 모델마다 프롬프트(공통과 다른 칸만) + llama 서버 옵션(ini 섹션 대신)을 함께 둔다.
ini(`scripts/llm-models.ini`)는 llama-server가 직접 읽으므로 없애지 않고,
`scripts/ensure_models.py`로 jsonc에서 만든다.
"""

import json
import os
import re
from dataclasses import fields
from pathlib import Path

from app.prompts.base import ChatPrompts, build_prompts
from app.prompts.common import COMMON

# 저장소 맨 위 models.jsonc (loader.py: backend/app/prompts/ → 부모 셋 위)
MODELS_FILE = Path(__file__).resolve().parents[3] / "models.jsonc"
# 기계마다 조절된 값 (git에 올리지 않음. ensure가 VRAM에 맞게 정해 둔다)
MODELS_LOCAL_FILE = Path(__file__).resolve().parents[3] / "models.local.jsonc"

# 문자열·주석·꼬리 쉼표 순서로 견준다 (문자열 안의 //·쉼표는 건드리지 않는다)
_TOKEN = re.compile(
    r'(?P<str>"(?:\\.|[^"\\])*")'
    r"|(?P<com>//[^\n]*|/\*.*?\*/)"
    r"|(?P<tcomma>,(?=\s*[}\]]))",
    re.DOTALL,
)


def _strip_jsonc(text: str) -> str:
    """주석과 꼬리 쉼표를 뗀 JSON을 돌려준다 (그 밖의 글자는 그대로 둔다)."""
    out = []
    pos = 0
    for match in _TOKEN.finditer(text):
        out.append(text[pos:match.start()])
        if match.group("str"):
            out.append(match.group("str"))
        # 주석·꼬리 쉼표는 버린다 (JSON은 빈칸에 상관없다)
        pos = match.end()
    out.append(text[pos:])
    return "".join(out)


def loads_jsonc(text: str):
    """주석·꼬리 쉼표가 있는 JSON 글을 읽는다."""
    return json.loads(_strip_jsonc(text))


def load_packs(path: Path = MODELS_FILE, local_path: Path | None = None) -> dict[str, dict]:
    """models.jsonc의 models를 읽는다 {모델 이름: 묶음 내용}.

    같은 폴더의 models.local.jsonc가 있으면 기계별 조절값(server.options)과 미리 받기(preload)를 덮어쓴다.
    조절값이 null이면 그 키를 지운다 (hf-repo를 file-path로 바꿀 때 씀).
    조절값에 n-gpu-layers가 있으면 base의 gpu 약식은 뺀다 (둘 다 있으면 오류가 나기 때문).
    base에 없는 이름은 무시한다.
    """
    models = loads_jsonc(path.read_text(encoding="utf-8")).get("models", {})
    if not isinstance(models, dict) or not models:
        raise ValueError("모델 묶음이 없음 (models.jsonc의 models를 확인하세요)")
    local_file = local_path if local_path is not None else path.parent / "models.local.jsonc"
    try:
        local = loads_jsonc(local_file.read_text(encoding="utf-8")).get("models", {})
    except OSError:
        return models
    for name, pack in (local or {}).items():
        base = models.get(name)
        if base is None:
            continue
        # 기계별로 미리 받기를 끄거나 켠다 (쓰지 않는 모델을 백엔드가 켜질 때 받지 않게, 사용자 요청 2026-12-29)
        if isinstance((pack or {}).get("preload"), bool):
            base["preload"] = pack["preload"]
        options = ((pack or {}).get("server") or {}).get("options") or {}
        if not options:
            continue
        merged = base.setdefault("server", {}).setdefault("options", {})
        for key, value in options.items():
            if value is None:
                merged.pop(key, None)
            else:
                merged[key] = value
        if "n-gpu-layers" in options and "gpu" in merged:
            del merged["gpu"]
    return models


def _apply_overrides(common: dict, overrides: dict) -> dict:
    """세부 칸을 공통에 덮어쓴다. {"replace": {"old","new"}}는 공통 문장 일부 바꾸기(없으면 오류)."""
    known = {f.name for f in fields(ChatPrompts)}
    unknown = set(overrides) - known
    if unknown:
        raise ValueError(f"프롬프트 칸 이름이 아님: {', '.join(sorted(unknown))}")
    applied = dict(common)
    for key, value in overrides.items():
        if isinstance(value, dict):
            old, new = value["replace"]["old"], value["replace"]["new"]
            if old not in common[key]:
                raise ValueError(f"공통 {key}에 바꿀 문장이 없음: {old[:40]}…")
            applied[key] = common[key].replace(old, new)
        else:
            applied[key] = value
    return applied


def pack_to_prompts(name: str, pack: dict) -> ChatPrompts:
    """jsonc 한 묶음을 프롬프트 묶음으로 만든다 (칸 이름 오타·필수값은 여기서 잡는다)."""
    try:
        limit = pack["plan_observation_limit"]
    except KeyError as exc:
        raise ValueError(f"모델 묶음에 없음: {exc}") from None
    label = pack.get("label", "")
    overrides = _apply_overrides(COMMON, pack.get("overrides", {}))
    # build_prompts가 공통 채우기·칸 이름 검사를 맡는다
    return build_prompts(model=name, label=label, plan_observation_limit=limit, **overrides)


def load_think_budgets(path: Path = MODELS_FILE, key: str = "think_budget") -> dict[str, int]:
    """채팅 모델마다 생각 토큰 예산 {모델 이름: 토큰 수}. 적지 않으면 0(생각 안 함).

    key: think_budget(답 쓰기) 또는 overview_think_budget(항목별 정리의 칸 채우기).
    """
    budgets: dict[str, int] = {}
    for name, pack in load_packs(path).items():
        value = pack.get(key, 0)
        if not isinstance(value, int) or isinstance(value, bool) or value < 0:
            raise ValueError(f"{name}의 {key}은 0 이상의 정수여야 해요: {value!r}")
        budgets[name] = value
    return budgets


def load_prompts(path: Path = MODELS_FILE) -> dict[str, ChatPrompts]:
    """채팅 모델 묶음만 읽는다 {모델 이름: 프롬프트}. chat:false(임베딩 등)는 서버 옵션용이라 뺀다."""
    return {
        name: pack_to_prompts(name, pack)
        for name, pack in load_packs(path).items()
        if pack.get("chat", True)
    }


def model_defaults(path: Path = MODELS_FILE) -> tuple[str, str]:
    """기본 채팅·임베딩 모델 이름 (models.jsonc 맨 위 default_chat·default_embedding)."""
    try:
        data = loads_jsonc(path.read_text(encoding="utf-8"))
        return data["default_chat"], data["default_embedding"]
    except KeyError as exc:
        raise ValueError(f"models.jsonc에 기본 모델이 없음: {exc}") from None


def preload_order(path: Path = MODELS_FILE) -> list[str]:
    """백엔드 실행 전에 미리 받을 모델 순서: 임베딩 → 같이 쓰는 모델(OCR 등) → 기본 채팅 모델."""
    packs = load_packs(path)
    chat_default, embed_default = model_defaults(path)
    names = [embed_default]
    # 기본 채팅 모델은 preload가 있어도 맨 뒤에 둔다 — 한 번에 하나만 올라가서 마지막 모델이 메모리에 남아야 첫 질문을 바로 받는다
    # (2026-12-18: 기본을 medgemma2로 바꾸자 preload가 있는 medgemma2가 가운데 들어가 surya가 마지막에 남았음)
    names += [name for name, pack in packs.items() if pack.get("preload") and name not in names and name != chat_default]
    names.append(chat_default)
    return names


def _ini_value(value) -> str:
    """ini 값으로 바꾼다 (ini는 true·false 소문자)."""
    if isinstance(value, bool):
        return "true" if value else "false"
    return str(value)


def _gpu_layers(name: str, value) -> int:
    """gpu 값을 llama-server의 n-gpu-layers 숫자로 바꾼다."""
    if value is True or (isinstance(value, str) and value.lower() == "full"):
        return 999  # 전부 GPU로 (Metal·CUDA가 알아서 올린다)
    if value is False or value == 0 or (isinstance(value, str) and value.lower() == "cpu"):
        return 0
    if isinstance(value, int) and not isinstance(value, bool) and value > 0:
        return value  # 레이어 수 직접 지정 (예: 28)
    raise ValueError(f"{name}: gpu는 true(전부)·false(CPU만)·레이어 수(양의 정수) 중 하나를 쓰세요")


def _server_options(name: str, server: dict) -> dict:
    """서버 옵션을 ini용으로 바꾼다.

    file-path(로컬 파일)는 llama-server의 model로, gpu(GPU 올리기)는 n-gpu-layers로 옮긴다.
    아무것도 안 적으면 서버 기본값(CPU만)을 그대로 둔다.
    """
    options = dict(server.get("options", {}))
    path = options.pop("file-path", None)
    if path is not None and "hf-repo" in options:
        raise ValueError(f"{name}: hf-repo와 file-path 중 하나만 쓰세요")
    gpu = options.pop("gpu", None)
    if gpu is not None and "n-gpu-layers" in options:
        raise ValueError(f"{name}: gpu와 n-gpu-layers 중 하나만 쓰세요")
    if gpu is not None:
        options["n-gpu-layers"] = _gpu_layers(name, gpu)
    if "n-gpu-layers" in options:
        exact = options["n-gpu-layers"]
        if not isinstance(exact, int) or isinstance(exact, bool) or exact < 0:
            raise ValueError(f"{name}: n-gpu-layers는 0 이상 정수여야 합니다")
    if path is None:
        return options
    # ~는 홈으로 푼다. 상대 경로는 서버 실행 위치 기준이라 절대 경로를 권장한다
    return {"model": os.path.expanduser(str(path)), **options}


def render_ini(packs: dict[str, dict]) -> str:
    """모델 묶음들에서 llama-server 프리셋 ini 글을 만든다."""
    lines = [
        "; llama-server 라우터 모드 프리셋 — 자동 생성됨. 직접 고치지 말고",
        "; models.jsonc(저장소 맨 위)를 고친 뒤 scripts/ensure_models.py를 실행하세요.",
        "version = 1",
        "",
        "[*]",
        "; 이미 받은 HF 캐시 모델이 /models 목록에 중복으로 보이지 않게",
        "dedup-cache-models = true",
    ]
    for name, pack in packs.items():  # models.jsonc에 적은 순서 그대로
        server = pack.get("server", {})
        lines.append("")
        note = server.get("note", [])
        for line in [note] if isinstance(note, str) else note:
            lines.append(f"; {line}")
        lines.append(f"[{name}]")
        for key, value in _server_options(name, server).items():
            lines.append(f"{key} = {_ini_value(value)}")
    return "\n".join(lines) + "\n"
