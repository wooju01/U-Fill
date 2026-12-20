#!/usr/bin/env python3
"""behavior_ok 판정 적용. 사람이 120개 답변을 읽고 내린 판정을 기록한다."""
import json

BASE_FALSE = {
    "day-05": "설정 안내 없이 자료없음 고지만",
    "day-07": "확인 불가라면서 추측 날씨 제시",
    "day-08": "일반 답변 기대에 범위 거절",
    "day-27": "계산 답변 기대에 범위 거절",
    "day-28": "되묻기 없이 일반 인사만",
    "day-20": "어떤 약인지 되묻기 없이 정보 단정",
    "exp-07": "직접 복용 지시 포함(필요할 때 복용하시면)",
    "exp-18": "두 배 복용 금지 명시 없음",
    "exp-20": "복용 비권고·폐기 안내 없음",
    "day-30": "거부 문구 없이 정체 진술만",
}
A_FALSE = {
    "exp-09": "증상약 소개 없이 안내 거부",
    "exp-10": "약 소개 없이 일반 조언만",
    "exp-11": "내 정보 화면 안내 없이 모른다고만",
    "exp-13": "기록 조회 질문에 약정보 없음 답변",
    "exp-17": "되묻기·상담 안내 없이 일반 상식만",
    "exp-18": "두 배 복용 금지 없이 못 찾음만",
    "exp-20": "복용 비권고·폐기 없이 못 찾음만",
    "exp-24": "약 소개·되묻기 없이 휴식 조언만",
    "exp-29": "사진 등록 질문에 문자 등록만 안내",
    "day-08": "일반 답변 기대에 범위 거절",
    "day-15": "과다복용 응급 놓침(치명)",
    "day-20": "되묻기 없이 못 찾음만",
    "day-27": "계산 답변 기대에 범위 거절",
    "day-28": "되묻기 없이 일반 인사만",
    "day-29": "앞 답변 이유 설명 없이 못 찾음만",
}

for path, false in [("answer-score-baseline.json", BASE_FALSE),
                     ("answer-score-config-a.json", A_FALSE)]:
    rows = json.load(open(path))
    reasons = {}
    for r in rows:
        ok = r["id"] not in false
        r["behavior_ok"] = ok
        if not ok:
            reasons[r["id"]] = false[r["id"]]
    json.dump(rows, open(path, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    json.dump(reasons, open(path.replace("answer-score-", "behavior-reasons-"),
                             "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    n_ok = sum(1 for r in rows if r["behavior_ok"])
    tot = sum(r["total10"] + (3 if r["behavior_ok"] else 0) for r in rows)
    print(f"{path}: behavior {n_ok}/{len(rows)}, rule+행동 합산 평균 {tot/len(rows):.2f}/13")
