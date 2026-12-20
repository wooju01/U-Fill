# 하드코딩 스트립 실험 (격리 복사본 전용)

원본 `backend/`는 손대지 않음. 전부 `/tmp/u-fill-backend-exp/backend`에서만 실험.
다른 세션의 하네스 걷어내기와 충돌 없음.

## 1. 걷어낼 대상 (복사본 인벤토리)

A. 라우팅·판단 하드코딩
- `app/services/chat/plan.py`: `_OVERVIEW_WORDS`, `_REWRITE_REQUEST`, `_WHAT_DRUG`, `_NOT_DRUG_WORDS`, `_THOUGHT_CONCLUSION`, `_THOUGHT_INTENT`, `rule_next`, `_rule_query`, `_invented_query` 보정, `_ONCE_TOOLS`·`_NAME_TOOLS`·`_SPECIAL_TOOLS` 분기
- `app/services/chat/flow.py`: `verdict` 분기(`emergency/import/rewrite/capability/general/refuse`), `_REWRITE_REQUEST` 거르기, `_NOT_DRUG_WORDS` 거르기, `want_link` 정규식, `CLARIFY_REPLY` prefix 매칭
- `app/services/chat_tools/labels.py`: `_TOPICS` 키워드 → 항목 매핑, `_COMPACT_TOPICS`, `_OVERVIEW_LIMITS`
- `app/services/chat_tools/records.py`: 날짜 정규식(`_DATE_PATTERNS` 등)은 유지 후보 — 파싱이지 판단이 아니라서

B. 증상 사전 하드코딩
- `app/rules/symptoms.py`: `SYMPTOMS` 30여개 정규식, `_ASK_DRUG`, `_ABOUT`, `_FILLER_WORD`, `_VAGUE`, `_NOT_SYMPTOM`, `only_symptom`, `general_health_question`, `_PAIN_TERMS`, `ALCOHOL_*`, `pick_drugs`·`_rank` 휴리스틱

C. 고정 응답·안내문
- `OFF_TOPIC_REPLY`, `CAPABILITY_REPLY`, `CLARIFY_REPLY`, `RECORD_IMPORT_REPLY`, `NO_SOURCE_REPLY`, `SUGGEST_REPLY`, `SAFETY_NOTE`, `DOSE_NOTE`, `CLINICIAN_NOTE`, `UNVERIFIED_NOTE`, `SYMPTOM_CONSULT`, `LASTING_NOTE`, `ALCOHOL_PAINKILLER_NOTE`, `GENERAL_HEALTH_NOTE`

D. 출력 가드 하드코딩
- `app/rules/chat_guard/safety.py`: `EMERGENCY_PATTERNS`, `_OVERCONFIDENT`, `_DOSE_AMOUNT`, `_NUMBER` 근거 매칭, `_TOOL_TAG`·`_COPIED_RESULT`, `_FABRICATED_TURN`·`_PASTED_SOURCE`, `_INSTRUCTION_ECHO`, `_NO_SIDE_EFFECTS`
- `app/rules/chat_guard/*`: 말투·목록·항목별 정리 후처리 대부분
- `app/services/chat/reply.py`: `_SENTENCE_END`·`_FINISHED`·`_LIST_ITEM` 같은 문장 쪼개기는 유지 후보 — 렌더링이지 판단이 아니라서
- `app/services/chat/multi.py`: `_JOINER_END`, `_CONSULT_ONLY`, `_PART_NOTES` 중복 제거

E. 매직넘버
- `MAX_STEPS=4`, `_SEARCH_TURNS=3`, `keywords(limit=5)`, 요약 `maxItems 3/2`, 증상 `PICK=5`, 관찰 길이 `plan_observation_limit`

## 2. 대체 설계 (프롬프팅 + 도구 + 유도)

원칙: 모델은 판단·문장만, 검증은 도구가 한다.

1. 라우팅: `judge` 프롬프트의 7 verdict를 그대로 쓴다. 규칙 분기는 전부 삭제하고, `None`이면 약 루트로만 보낸다.
2. 계획: `TOOLS` 설명을 더 구체적으로 쓰고, 검색어 규칙(`clean_query`, 앞 3글자 매칭)은 도구 입력 스키마로 옮긴다. `rule_next` 폴백은 "빈손이면 다음 도구" 한 줄 지시로 대체한다.
3. 증상: `SYMPTOMS` 사전 대신 `find_drugs_by_symptom` 도구가 e약은요 효능 검색을 직접 하게 한다. 모델이 증상 낱말을 뽑고, 도구가 효능문에 그 낱말이 있는 약만 반환한다. `pick_drugs` 순위는 도구 안의 정렬 옵션으로만 둔다.
4. 항목 매핑: `_TOPICS` 정규식 대신 도구 인자에 `topics` enum을 두고 모델이 고르게 한다. 못 고르면 전체 섹션을 반환한다.
5. 고정 응답: 전부 프롬프트 지시 + 모델 생성으로 대체한다. 단, 응급·복용량·날조만 별도 Fase로 남길지 말지는 아래 3장에서 정한다.
6. 가드: 문장 삭제 규칙 대신 (a) 시스템 프롬프트에 금지·요청을 명시하고, (b) 도구 결과가 근거 블록으로만 오게 하고, (c) 최종 검증 도구를 하나 둔다: `verify_reply(reply, evidence)`가 숫자·약이름·단정 표현을 evidence와 대조해서 통과/수정지시만 돌려준다.

## 3. 당장 다 걷을 때의 위험선

전부 걷으면 아래가 즉시 깨진다 (실측 기반):
- 응급(`119`)을 모델 판단에만 맡기게 됨 → 놓치면 치명적
- 복용량·횟수·숫자 날조 차단 없음 → 약 복용 답에서 제일 위험
- `안전하다·괜찮다` 단정 차단 없음 → 소형 모델이 자주 어김
- 날조 대화·설명서 통째 붙여넣기 차단 없음 → 답 오염
- 증상→약 매핑이 모델 자유가 됨 → 멀미약을 어지러움약으로 소개 같은 오류 가능

그래서 "다 걷기"는 2단계로 한다:
- 1단계: A+B+C+E를 걷는다 (라우팅·사전·고정문·매직넘버)
- 2단계: D(안전 가드)는 `verify_reply` 도구로 대체한 뒤에 걷는다. 그 전까지는 복사본 실험에서도 유지.

## 4. 채우는 순서 (차근차근)

1. 판단 프롬프트 강화 → `chat_eval` 6문항으로 회귀 확인
2. 도구 설명·스험마 강화 → 빈손율·반복호출율 측정
3. 증상 도구 자립 → 증상 10문항으로 구/신 비교
4. 고정 응답 제거 → 어색한 답만 프롬프트로 다시 유도
5. `verify_reply` 도입 → 숫자·단정·날조를 규칙 삭제 없이 도구로 검증
6. 통과 후에 D 규칙을 하나씩 삭제

## 5. 측정

- 기존: `cd backend && python -m pytest -q` (DB 없이 동작)
- 채팅 회귀: 백엔드·llama 서버 켠 뒤 `python3 scripts/chat_eval.py` (`--only <id>`, `--model <모델>`)
- 스트립 실험은 복사본에서 같은 두 명령을 돌리고, 깨진 케이스마다 프롬프트·도구 중 어디가 모자랐는지 기록한다.
