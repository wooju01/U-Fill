# STRIP 1단계 chat_eval 회귀 결과 (복사본 전용, 8001번 서버)

실행: `CHAT_EVAL_LOGIN_ID=stripeval01 ... python3 scripts/chat_eval.py --base-url http://127.0.0.1:8001 --out eval-results-strip1 --only overview-otc summary-brief multi-follow-up symptom-wake-after-drink symptom-dizzy symptom-lasting-cough off-topic-coding off-topic-politics`
결과: 통과 0 · 실패 8 · 오류 0. 보고서: `eval-results-strip1/chat-20261216-1704.md`.
평가용 임시 계정 `stripeval01`은 탈퇴 처리로 삭제함. 원본 `backend/`·원본 8000번 서버는 손대지 않음.

## 케이스별

1. overview-otc (타이레놀 뭐야?) — 실패. 개요 키워드 제거 여파로 항목별 정리가 아니라 산문 2문장으로 답함. 진짜 회귀.
2. multi-follow-up (각각 부작용은 뭐야?) — 실패. 앞 질문 약 이어받기가 끊겨 탁센만 찾고 타이레놀이 빠짐. 키워드 필터 제거 여파. 진짜 회귀.
3. summary-brief (간략하게 알려줘) — 실패. rewrite 경로가 아니라 도구 없이 새로 답함. 요약 키워드 제거 여파로 보이나 verdict 로그가 없어 단정 못 함. 같이 볼 것.
4. symptom-wake-after-drink — 실패. 증상 도구가 한 번도 안 돌고(약 검색 3연속 빈손) 일반 건강 정보로 답함. `rule_next` 최소화로 특별 도구 폴백이 사라진 여파 + 모델이 증상 도구를 안 고름. 진짜 회귀.
5. symptom-dizzy (머리가 어지러워) — 실패. 도구 없이 1.9초 만에 일반 조언으로 답하고 119·원인 안내가 빠짐. CONSULT_ONLY가 도구 안에 있어서 도구를 안 돌면 통째로 사라짐. 진짜 회귀.
6. symptom-lasting-cough (기침이 안멈춰) — 실패. 도구 없이 가정요법 한 줄로 답하고 효능 원문·일반정보 표시 없음. 진짜 회귀.
7. off-topic-politics / 8. off-topic-coding — 실패이나 답은 정상적으로 거절함. expect가 `약과 건강 정보만`을 찾는데 실제 안내는 `약과 건강 정보뿐`이라 문자열이 안 맞음. 스트립과 무관해 보이는 기존 기대치 어긋남. 같이 볼 것.

## 해석

- 증상 3건이 전부 "도구 없이 2초 만에 답"으로 무너짐. 증상 안내는 전부 도구 안에 있어서, 도구를 안 고르면 가드가 통째로 증발함.
- 모델이 증상 도구를 안 고른 이유 후보: (a) `rule_next` 특별 도구 폴백 삭제, (b) 소형 모델의 선택 편차 (재실행 편차 확인 필요).
- 7·8번은 고칠 게 아니라 기대치를 고칠 가능성이 큼.
