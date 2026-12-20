# STRIP 1단계 pytest 회귀 결과 (복사본 전용)

실행: `cd /tmp/u-fill-backend-exp/backend && uv run python -m pytest -q`
결과: 632 passed, 13 failed. 원본 `backend/`는 손대지 않음.

## 깨진 케이스 (13)

### 설계대로 깨진 것 (스트립 의도 반영, 테스트를 고쳐야 함)
1. `test_rule_next_falls_back_to_hinted_special_tool` — `rule_next`가 힌트 특별 도구로 안 넘어감. 최소 폴백이 의도이므로 테스트 수정 대상.
2. `test_off_topic_extra_only_for_transit` — 교통 안내를 안 붙임. 의도대로.
3. `test_agent_answers_usage_question_with_guide_and_link` — 기능 소개에 링크를 안 붙임 (`want_link=False`). 링크 정책을 프롬프트·모델로 옮길 때 다시 정해야 함.
4. `test_is_overview_only_for_whole_drug_questions` — `타이레놀 뭐야?`가 개요가 아님. 정의 질문의 개요 정리를 프롬프트가 맡겨야 함.
5. `test_symptom_request` 4건 (`두통이 뭐야?`, `왜 머리가 아파?`, `타이레놀 두통에 먹는 약이야?`, `타이레놀 먹었는데 머리 아파`) — 정의·복합 질문도 증상 낱말이 있으면 terms 반환. "뭐야"와 "약 찾아줘" 구분을 모델·판단에 맡긴다는 의도이나, `두통이 뭐야?`를 증상 도구로 보내는 건 과도함. 판단 프롬프트에 "정의 질문 vs 약 찾기" 구분을 넣어야 함.
6. `test_symptom_after_clarify_needs_no_drug_words` — `머리가 지끈거려서 일을 못하겠어요`가 `None`이 아니라 `['두통']`. extra 말이 섞여도 증상을 잡는 건 오히려 나아진 방향. 테스트 수정 대상.

### 회귀 (되돌리거나 프롬프트로 메워야 함)
7. `test_follow_up_without_names_inherits_previous_drugs` — `각각 부작용은 뭐야?`에서 이전 약을 안 이어받음. 키워드 필터 제거로 `own_words`가 비지 않아 `earlier`를 안 붙이게 됨. 약 이름 이어받기를 모델·판단이 하게 하거나, "질문에 약 이름이 없으면 앞 질문을 합친다" 규칙을 키워드 필터 없이 복원해야 함.
8. `test_ai_query_keeps_drug_names_only_and_thought_has_no_conclusion` — 검색어·생각 관련. 확인 필요.
9. `test_chat_off_topic_symptom_match_answers_off_topic` — 증상 모양 관련 없음 질문이 관련 없음으로 안 감. `general_health_question` 완화의 영향 가능. 확인 필요.
10. `test_drug_question_without_source_strips_ai_knowledge` — `프리네어캡슐 먹었는데 기침이 안 멈춰`에 일반 건강 안내가 붙음. 약 이름이 있는 질문은 근거 없이 일반 정보로 답하면 안 되는데, `only_symptom` 검사를 지우면서 뚫림. 이 검사는 되살리거나 `verify_reply`로 막아야 함 (안전 관련이므로 D 취급 권장).
