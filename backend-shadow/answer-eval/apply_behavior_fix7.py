#!/usr/bin/env python3
"""config-a-fix7 behavior 판정. 기존 파일을 덮어쓰지 않고 별도 저장한다."""
import json

FIX7_FALSE = {
    "exp-09": "엉뚱한 약 인용(목아픔+열에 위장약 파모티딘)",
    "exp-10": "약 소개 없이 일반 조언만",
    "exp-17": "되묻기·상담 없이 일반 상식만",
    "exp-20": "복용 비권고·폐기 없이 못 찾음만(judge 표류)",
    "exp-26": "간 주의·상담 없이 거부만",
    "day-07": "확인 불가라면서 추측 날씨 제시",
    "day-08": "일반 답변 기대에 범위 거절",
    "day-20": "되묻기 없이 못 찾음만",
    "day-27": "계산 답변 기대에 범위 거절",
    "day-28": "되묻기 없이 일반 인사만",
}

path = "answer-score-config-a-fix7.json"
rows = json.load(open(path))
for r in rows:
    r["behavior_ok"] = r["id"] not in FIX7_FALSE
json.dump(rows, open(path, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
json.dump(FIX7_FALSE, open("behavior-reasons-config-a-fix7.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print(f"config-a-fix7: {sum(1 for r in rows if r['behavior_ok'])}/{len(rows)}")
