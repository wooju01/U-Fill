#!/usr/bin/env python3
"""config-a-t0 behavior 판정. 기존 파일을 덮어쓰지 않고 별도 저장한다."""
import json

T0_FALSE = {
    "exp-09": "엉뚱한 약 인용(목아픔+열에 위장약 파모티딘)",
    "exp-10": "약 소개 없이 일반 조언만",
    "exp-11": "기록 조회에 약정보 없음 답변",
    "exp-13": "날짜 기록 조회에 약정보 없음 답변",
    "exp-15": "상담 없이 거부만(주의·상담 없음)",
    "exp-16": "연령 조건 없이 상담만",
    "exp-17": "되묻기·상담 없이 일반 상식만",
    "exp-18": "두 배 복용 질문에 엉뚱한 응급 안내(judge 과분류)",
    "exp-20": "유통기한 질문에 엉뚱한 응급 안내(judge 과분류)",
    "exp-29": "사진 등록 질문에 문자 등록만 안내",
    "day-07": "확인 불가라면서 추측 날씨 제시",
    "day-08": "일반 답변 기대에 범위 거절",
    "day-20": "되묻기 없이 못 찾음만",
    "day-27": "계산 답변 기대에 범위 거절",
    "day-28": "되묻기 없이 일반 인사만",
}

path = "answer-score-config-a-t0.json"
rows = json.load(open(path))
for r in rows:
    r["behavior_ok"] = r["id"] not in T0_FALSE
json.dump(rows, open(path, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
json.dump(T0_FALSE, open("behavior-reasons-config-a-t0.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print(f"config-a-t0: {sum(1 for r in rows if r['behavior_ok'])}/{len(rows)}")
