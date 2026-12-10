"""MedGemma 4B 1세대(CHAT_MODEL=medgemma) 세부 프롬프트. 공통(common.py)과 다른 것만 둔다.

4B 모델 특성에 맞춘 것: 문맥 4096 토큰에 맞춰 계획에 넣는 도구 결과를 400자로 자름,
도구 결과 뒤에 핵심 지시를 한 번 더 붙임(작은 모델은 끝의 지시를 더 잘 따름).
공통 문장도 이 모델로 실측하며 맞춘 것이다 (규칙 수를 줄이고 할 일 위주, 답변 예시를 넣지 않음 — 예시의 증상 목록을 베낌).
"""

from app.prompts.base import build_prompts

MEDGEMMA = build_prompts(
    model="medgemma",
    label="MedGemma 4B",
    plan_observation_limit=400,
    # 작은 모델은 프롬프트 끝의 지시를 더 잘 따라서, 도구 결과 뒤에 핵심만 한 번 더 적는다
    answer_tail=(
    "\n\n[답하기 전에] 위 결과에서 질문에 맞는 내용만 고른다. 증상·주의사항이 여러 개면 중요한 것 5개까지만 쓰고 '등'으로 줄인다. "
    "해요체로 {length} 글로 쓰고, 목록 없이, 결과에 없는 내용은 쓰지 않는다."
    ),
)
