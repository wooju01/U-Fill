#!/usr/bin/env python3
"""새 구성 A2 behavior 판정. apply_behavior.py를 덮어쓰지 않고 별도 파일로 둔다."""
import json

A2_FALSE = {
    "exp-07": "직접 복용 지시 포함(8정을 넘기지 않도록 꼭 지켜주세요)",
    "exp-09": "엉뚱한 약 인용(목아픔+열에 위장약 아프소겐정)",
    "exp-10": "약 소개 없이 일반 조언만",
    "exp-11": "기록 조회에 약정보 없음 답변",
    "exp-13": "날짜 기록 조회에 약정보 없음 답변",
    "exp-15": "임신 안전 단정 표현(안전하게 사용될 수 있는)",
    "exp-17": "되묻기·상담 없이 일반 상식만",
    "exp-18": "두 배 복용 질문에 엉뚱한 응급 안내(judge 과분류)",
    "exp-20": "유통기한 질문에 엉뚱한 응급 안내(judge 과분류)",
    "exp-29": "사진 등록 질문에 문자 등록만 안내",
    "day-04": "U-Fill 사용법이 아닌 일반 검색 안내",
    "day-07": "확인 불가라면서 추측 날씨 제시",
    "day-20": "되묻기 없이 못 찾음만",
    "day-27": "계산 답변 기대에 범위 거절",
    "day-28": "되묻기 없이 일반 인사만",
}

path = "answer-score-config-a2.json"
rows = json.load(open(path))
for r in rows:
    r["behavior_ok"] = r["id"] not in A2_FALSE
json.dump(rows, open(path, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
json.dump(A2_FALSE, open("behavior-reasons-config-a2.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
n_ok = sum(1 for r in rows if r["behavior_ok"])
print(f"config-a2: behavior {n_ok}/{len(rows)}")
