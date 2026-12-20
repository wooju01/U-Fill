"""채팅 모델별 프롬프트 묶음 — opencode식 .jsonc(models.jsonc 하나에 여러 모델)에서 읽는다.

새 모델 넣을 때: models.jsonc의 models에 한 묶음 추가(프롬프트·서버 옵션) →
scripts/ensure_models.py로 scripts/llm-models.ini 다시 만들기 →
scripts/chat_eval.py 질문 세트로 확인 → models.jsonc의 default_chat을 바꿈.
PROMPTS 등록은 파일을 읽어 자동이다.
등록되지 않은 모델은 시험하지 않은 프롬프트로 답하지 않도록 채팅이 오류를 낸다.
"""

from app.prompts.base import ChatPrompts
from app.prompts.loader import load_prompts

PROMPTS: dict[str, ChatPrompts] = load_prompts()


def prompts_for(model: str) -> ChatPrompts | None:
    return PROMPTS.get(model)


__all__ = ["ChatPrompts", "PROMPTS", "prompts_for"]
