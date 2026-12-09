"""채팅 모델별 프롬프트. CHAT_MODEL에 맞는 묶음을 고른다.

다른 모델로 바꿀 때는 `<모델>.py`에 그 모델을 시험해 맞춘 묶음을 만들고 PROMPTS에 등록한다.
등록되지 않은 모델은 다른 모델용 프롬프트를 그대로 쓰지 않도록 채팅이 오류를 낸다.
"""

from app.prompts.base import ChatPrompts
from app.prompts.medgemma import MEDGEMMA

PROMPTS: dict[str, ChatPrompts] = {p.model: p for p in (MEDGEMMA,)}


def prompts_for(model: str) -> ChatPrompts | None:
    return PROMPTS.get(model)


__all__ = ["ChatPrompts", "PROMPTS", "prompts_for"]
