"""채팅 모델별 프롬프트 묶음 — opencode식 .jsonc(models.jsonc 하나에 여러 모델)에서 읽는다.

새 모델 넣을 때: models.jsonc의 models에 한 묶음 추가(프롬프트·서버 옵션) →
scripts/ensure_models.py로 scripts/llm-models.ini 다시 만들기 →
scripts/chat_eval.py 질문 세트로 확인 → models.jsonc의 default_chat을 바꿈.
PROMPTS 등록은 파일을 읽어 자동이다.
등록되지 않은 모델은 시험하지 않은 프롬프트로 답하지 않도록 채팅이 오류를 낸다.
"""

from app.prompts.base import ChatPrompts
from app.prompts.loader import load_prompts, load_think_budgets

PROMPTS: dict[str, ChatPrompts] = load_prompts()
# 답 쓰기에서 모델이 먼저 생각할 토큰 수 (models.jsonc 묶음의 think_budget, 없으면 0 = 생각 안 함)
THINK_BUDGETS: dict[str, int] = load_think_budgets()
# 항목별 정리(칸 채우기)에서 먼저 생각할 토큰 수 (overview_think_budget, 없으면 0 = 생각 켜지 않음)
OVERVIEW_THINK_BUDGETS: dict[str, int] = load_think_budgets(key="overview_think_budget")


def prompts_for(model: str) -> ChatPrompts | None:
    return PROMPTS.get(model)


def think_budget_for(model: str) -> int:
    return THINK_BUDGETS.get(model, 0)


def overview_think_budget_for(model: str) -> int:
    return OVERVIEW_THINK_BUDGETS.get(model, 0)


__all__ = ["ChatPrompts", "PROMPTS", "THINK_BUDGETS", "OVERVIEW_THINK_BUDGETS", "prompts_for", "think_budget_for", "overview_think_budget_for"]
