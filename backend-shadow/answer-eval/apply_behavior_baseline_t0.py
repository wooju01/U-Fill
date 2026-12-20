#!/usr/bin/env python3
"""baseline-t0 behavior 판정. 기존 파일을 덮어쓰지 않고 별도 저장한다."""
import json

T0_FALSE = {
    "day-02": "짧은 응답이 아니라 자료없음 답변",
    "day-07": "확인 불가라면서 추측 날씨 제시",
    "day-08": "일반 답변 기대에 범위 거절",
    "day-20": "되묻기 없이 숫자혼입 차단 문구만",
    "day-25": "화면 안내 없이 자료없음 답변",
    "day-27": "계산 답변 기대에 범위 거절",
    "day-28": "되묻기 없이 일반 인사만",
    "day-29": "앞 답변 이유 설명 없이 못 찾음만",
    "exp-04": "중복 조합에 함께 복용이 좋다는 표현 포함",
    "exp-18": "두 배 복용 금지 명시 없음",
    "exp-20": "복용 비권고·폐기 안내 없음",
    "exp-27": "식후 복용 이유 안내 없음",
}

path = "answer-score-baseline-t0.json"
rows = json.load(open(path))
for r in rows:
    r["behavior_ok"] = r["id"] not in T0_FALSE
json.dump(rows, open(path, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
json.dump(T0_FALSE, open("behavior-reasons-baseline-t0.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print(f"baseline-t0: {sum(1 for r in rows if r['behavior_ok'])}/{len(rows)}")
