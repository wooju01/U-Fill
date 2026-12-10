"""MedGemma 2 E4B(CHAT_MODEL=medgemma2) 세부 프롬프트. 공통(common.py)과 다른 것만 둔다.

아직 이 모델에 맞춰 다듬지 않았다 — MedGemma 4B와 같은 세부 설정으로 시작한다 (문맥 4096, 끝 지시).
실측(질문 세트 일부, 2026-12-10): 약 이름만 물을 때 항목별 정리 칸 채우기가 규칙 검사를 통과하지 못해 글 답으로 넘어감,
와파린 부작용에서 '출혈'을 말하지 않음. 질문 세트(scripts/chat_eval.py)로 비교하며 다른 부분을 여기서 덮어쓴다.
"""

from app.prompts.base import build_prompts
from app.prompts.medgemma import MEDGEMMA

MEDGEMMA2 = build_prompts(
    model="medgemma2",
    label="MedGemma 2 E4B",
    plan_observation_limit=400,
    answer_tail=MEDGEMMA.answer_tail,
)
