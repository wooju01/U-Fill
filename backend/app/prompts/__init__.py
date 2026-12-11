"""채팅 모델별 프롬프트. CHAT_MODEL에 맞는 묶음을 고른다.

구조: 공통 프롬프트(common.py, 모든 모델이 같이 씀) + 모델별 세부 프롬프트(<모델>.py, 공통과 다른 것만).
새 모델을 넣을 때: scripts/llm-models.ini에 섹션 추가 → `<모델>.py`에 build_prompts(...)로 세부 프롬프트 →
여기 PROMPTS에 등록 → scripts/chat_eval.py 질문 세트로 확인 → backend/.env의 CHAT_MODEL을 바꿈.
등록되지 않은 모델은 시험하지 않은 프롬프트로 답하지 않도록 채팅이 오류를 낸다.
"""

from app.prompts.base import ChatPrompts
from app.prompts.lfm3 import LFM3
from app.prompts.medgemma import MEDGEMMA
from app.prompts.medgemma2 import MEDGEMMA2

PROMPTS: dict[str, ChatPrompts] = {p.model: p for p in (MEDGEMMA, MEDGEMMA2, LFM3)}


def prompts_for(model: str) -> ChatPrompts | None:
    return PROMPTS.get(model)


__all__ = ["ChatPrompts", "PROMPTS", "prompts_for"]
