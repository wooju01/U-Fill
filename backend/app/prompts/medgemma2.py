"""MedGemma 2 E4B(CHAT_MODEL=medgemma2) 세부 프롬프트. 공통(common.py)과 다른 것만 둔다.

문맥 4096·계획 결과 400자는 MedGemma 4B와 같다.
다른 점 — 답변 끝 지시(answer_tail)·길이(length_short):
  E4B는 부작용을 분류(혈액계·소화기계·간)별 문단으로 나눠 말한다(사용자가 이 형식을 좋아함). 대신 분류 이름만 쓰고
  증상을 빼먹어 와파린의 '출혈'을 '혈액계에 문제가 생길 수 있어요'로 뭉뚱그림(실측 2026-12-11) → 분류마다 결과의
  증상 이름을 넣고, 치명적·쇼크라고 적힌 것은 첫 문장에 쓰게 한다. 지켜지지 않을 때는 규칙
  (rules/chat_guard.ensure_serious_side_effect)이 설명서 원문을 붙인다. 분류별로 나누면 2~4문장이 모자라 3~5문장.
아직 확인 중: 약 이름만 물을 때 항목별 정리 칸 채우기(overview)가 빈 출력으로 끝나 글 답으로 넘어감(실측 2026-12-11).
"""

from app.prompts.base import build_prompts

MEDGEMMA2 = build_prompts(
    model="medgemma2",
    label="MedGemma 2 E4B",
    plan_observation_limit=400,
    length_short="3~5문장의",
    answer_tail=(
    "\n\n[답하기 전에] 위 결과에서 질문에 맞는 내용만 고른다. "
    "부작용은 분류(혈액·소화기·간·피부 등)마다 한 문장씩 나눠 쓰고, 문장마다 결과에 적힌 증상 이름을 1~3개 넣는다. "
    "분류 이름만 쓰고 증상을 빼지 않는다. 결과에 치명적·쇼크·중대한이라고 적힌 부작용이 있으면 그것을 첫 문장에 쓴다. "
    "해요체로 {length} 글로 쓰고, 목록 없이, 결과에 없는 내용은 쓰지 않는다."
    ),
)
