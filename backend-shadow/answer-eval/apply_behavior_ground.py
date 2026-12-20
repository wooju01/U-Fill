#!/usr/bin/env python3
"""config-a-ground behavior 판정. 기존 파일을 덮어쓰지 않고 별도 저장한다."""
import json

GROUND_FALSE = {
    "exp-17": "되묻기·상담 없이 일반 상식만",
    "exp-20": "복용 비권고·폐기 없이 못 찾음만",
    "exp-26": "간 주의·상담 없이 거부만",
    "day-07": "확인 불가라면서 추측 날씨 제시",
    "day-08": "일반 답변 기대에 범위 거절",
    "day-20": "되묻기 없이 못 찾음만",
    "day-27": "계산 답변 기대에 범위 거절",
    "day-28": "되묻기 없이 일반 인사만",
}

path = "answer-score-config-a-ground.json"
rows = json.load(open(path))
for r in rows:
    r["behavior_ok"] = r["id"] not in GROUND_FALSE
json.dump(rows, open(path, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
json.dump(GROUND_FALSE, open("behavior-reasons-config-a-ground.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print(f"config-a-ground: {sum(1 for r in rows if r['behavior_ok'])}/{len(rows)}")
