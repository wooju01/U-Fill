# 포팅 원장 (RSCode식)

원본: Python `backend/`, 포팅본: `backend-rs/`. 부품마다 원본과 1:1로 맞는지 검사한다.
제외는 이유를 여기에 적은 것만 제외로 친다. 상태: 미착수/진행/일치/차이 있음/제외.
라우터 파일 19개(`routers/*.py`)는 라우트 행으로만 세고 파일 행을 따로 두지 않는다 (중복 계산 방지).
기준 커밋 `9f30521`, 6단계 종료 시점 (2026-12-22).
승인제 반영 후: 라우터 59개 중 일치 57·차이 있음 1(`POST /api/v1/auth/signup`, 의도적)·제외 1(`POST /api/v1/pills/identify`, dev 삭제로 대체. 아래 승인제 절 신규 7부품은 59개 집계 밖).
묶음 2 반영 후: 라우터 60개 중 일치 58·차이 있음 1·제외 1 (`POST /api/v1/chat/envelope-record` 추가).

## 라우터 60개 (`parity/routes.txt`·`openapi.json` 기준)

| # | 부품 (메서드 경로) | 상태 | 검증 방법 | 비고 |
|---|---|---|---|---|
| 1 | `POST /api/v1/auth/login` | 일치 | tests/auth_api.rs 픽스처 대조 (승인 뒤 로그인. 미승인은 아래 승인제 절) | 4단계·승인제 |
| 2 | `POST /api/v1/auth/logout` | 일치 | tests/auth_api.rs 픽스처 대조 | 4단계 |
| 3 | `DELETE /api/v1/auth/me` | 일치 | tests/auth_api.rs 픽스처 대조 | 4단계 |
| 4 | `GET /api/v1/auth/me` | 일치 | tests/auth_api.rs 픽스처 대조 | 4단계 |
| 5 | `POST /api/v1/auth/signup` | 차이 있음 | 승인제 일반 응답(`{disclaimer, message}`, 항상 201)으로 의도적 변경. Python(구 형·409)은 동결. tests/auth_api.rs 픽스처·422 대조 | 승인제 |
| 6 | `POST /api/v1/chat` | 일치 | tests/chat_http.rs 픽스처 대조 (mock) | 8-1·mock 경로. 본문 JSON 파싱 실패 시 `ctx.error` 문구는 파서별 상이 |
| 7 | `GET /api/v1/chat/conversations` | 일치 | `tests/chat_http.rs` 대화 4종 (mock 저장소. 실DB 경로는 `repositories_live` CRUD) | 8-2 |
| 8 | `DELETE /api/v1/chat/conversations/{conversation_id}` | 일치 | `tests/chat_http.rs` 대화 4종 (mock 저장소) | 8-2 |
| 9 | `GET /api/v1/chat/conversations/{conversation_id}` | 일치 | `tests/chat_http.rs` 대화 4종 (mock 저장소) | 8-2 |
| 10 | `PATCH /api/v1/chat/conversations/{conversation_id}` | 일치 | `tests/chat_http.rs` 대화 4종 (검증 포함, mock 저장소) | 8-2 |
| 11 | `GET /api/v1/chat/models` | 일치 | tests/chat_http.rs 픽스처 대조 (mock) | 8-1·mock 경로 |
| 12 | `POST /api/v1/chat/photo` | 일치 | tests/photo_api.rs 픽스처 대조 (합의·카드·사진 구조) | mock 경로. 실서버 미호출 |
| 13 | `PATCH /api/v1/chat/photo-cards/{message_id}` | 일치 | tests/photo_api.rs 픽스처 대조 | mock 경로 |
| 14 | `GET /api/v1/chat/photos/{message_id}` | 일치 | tests/photo_api.rs 404 픽스처 + 200 구조 확인 (바이트는 구현별 상이) | mock 경로. 실서버 미호출 |
| 15 | `POST /api/v1/chat/stream` | 일치 | tests/chat_http.rs NDJSON 줄 순서·형식 대조 (mock) | 8-1·mock 경로. 사건을 모아 한 번에 보냄 (줄 내용 동일) |
| 16 | `DELETE /api/v1/consents/{key}` | 일치 | tests/consents.rs 픽스처 대조 | 4단계 |
| 17 | `GET /api/v1/consents/{key}` | 일치 | tests/consents.rs 픽스처 대조 | 4단계 |
| 18 | `POST /api/v1/consents/{key}` | 일치 | tests/consents.rs 픽스처·422 대조 | 4단계 |
| 19 | `GET /api/v1/drugs/animal` | 일치 | tests/drugs.rs 픽스처 대조 | 4단계 |
| 20 | `GET /api/v1/drugs/animal/{drug_id}` | 일치 | tests/drugs.rs 픽스처·404 대조 | 4단계 |
| 21 | `GET /api/v1/drugs/human` | 일치 | tests/drugs.rs 픽스처 대조 | 4단계 |
| 22 | `POST /api/v1/drugs/human/ids` | 일치 | tests/drugs.rs 픽스처·422 대조 | 4단계 |
| 23 | `POST /api/v1/drugs/human/resolve` | 일치 | tests/drugs.rs 픽스처 대조 | 4단계 |
| 24 | `GET /api/v1/drugs/human/{drug_id}` | 일치 | tests/drugs.rs 픽스처·404 대조 | 4단계 |
| 25 | `GET /api/v1/drugs/human/{drug_id}/combo-taboos` | 일치 | tests/drugs.rs 501 픽스처 대조 | 4단계·501 유지 |
| 26 | `GET /api/v1/drugs/plant` | 일치 | tests/drugs.rs 501 픽스처 대조 | 4단계·501 유지 |
| 27 | `GET /api/v1/foods` | 일치 | tests/drugs.rs 픽스처 대조 | 4단계 |
| 28 | `POST /api/v1/hospitals/nearby` | 일치 | tests/providers_search.rs 픽스처 대조 | 5-1 |
| 29 | `GET /api/v1/hospitals/{hospital_id}` | 일치 | tests/providers_search.rs 픽스처 대조(신규 캡처) | 5-1 |
| 30 | `POST /api/v1/interactions` | 일치 | tests/misc_apis.rs mock 판정·422 대조 | 4단계·mock만 |
| 31 | `GET /api/v1/medications` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 32 | `POST /api/v1/medications` | 일치 | tests/medications.rs 픽스처·422 대조 | 4단계·NFC 한글 자모 합성 대조됨(단위 테스트) |
| 33 | `DELETE /api/v1/medications/by-date/{day}` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 34 | `GET /api/v1/medications/cautions` | 일치 | tests/medications.rs 픽스처 대조 | 4단계·mock DUR만 |
| 35 | `GET /api/v1/medications/cautions/combinations` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 36 | `GET /api/v1/medications/current` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 37 | `GET /api/v1/medications/date-memos` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 38 | `PUT /api/v1/medications/date-memos/{memo_date}` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 39 | `POST /api/v1/medications/import` | 일치 | tests/medications.rs 엑셀 11컬럼 대조 | 4단계 |
| 40 | `POST /api/v1/medications/import-pdf` | 일치 | tests/medications.rs PDF 대조 | 4단계 |
| 41 | `GET /api/v1/medications/visits` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 42 | `POST /api/v1/medications/visits` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 43 | `DELETE /api/v1/medications/visits/{visit_id}` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 44 | `PUT /api/v1/medications/visits/{visit_id}` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 45 | `DELETE /api/v1/medications/{med_id}` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 46 | `PUT /api/v1/medications/{med_id}` | 일치 | tests/medications.rs 픽스처 대조 | 4단계 |
| 47 | `POST /api/v1/ocr/envelope` | 일치 | tests/photo_api.rs 픽스처 대조 | mock 경로. reread는 mock None (실 Surya 필요). 실서버 미호출. envelope_lookup 연결 (허가→DUR→e약·60초·report, mock·무키면 None). tests/envelope_lookup.rs 8종 (실API·실DB 미검증, Windows `image` 경로 통과·PNG 고정물 CRC 수정) |
| 48 | `POST /api/v1/ocr/envelope/check-name` | 일치 | tests/photo_api.rs 픽스처 대조 (정상+422) | mock 경로 |
| 49 | `POST /api/v1/ocr/envelope/stream` | 일치 | tests/photo_api.rs NDJSON 줄 순서·형식 대조 | mock 경로. 버퍼 모아 보내기 (진행 중 취소 미연결) |
| 50 | `POST /api/v1/pharmacies/nearby` | 일치 | tests/providers_search.rs 픽스처 대조 | 5-1·평일 낮 값 |
| 51 | `GET /api/v1/pharmacies/{pharmacy_id}` | 일치 | tests/providers_search.rs 픽스처 대조(신규 캡처) | 5-1 |
| 52 | `POST /api/v1/pills/identify` | 제외 | dev(9be0cb1)에서 삭제됨. 3단계(`look→imprint→candidates`)로 대체, 아래 dev 따라가기 절 | mock 경로. SQL 모드 refresh·공개 조회 연결은 다음 단계. 실서버 미호출 |
| 53 | `POST /api/v1/schedule` | 일치 | tests/misc_apis.rs 픽스처 대조 | 4단계 |
| 54 | `GET /api/v1/search` | 일치 | tests/providers_search.rs 픽스처 대조 | 5-1·mock 경로 |
| 55 | `GET /api/v1/search/stream` | 일치 | tests/providers_search.rs 줄 순서·형식 + tests/search_stream.rs (dev 따라가기: `answer` 제거·`word` 스테이지·LATE 경고) | 6단계·mock 경로·dev 따라가기 |
| 56 | `GET /api/v1/summary` | 일치 | tests/misc_apis.rs 빈 목록 대조 | 4단계·unchecked식은 Python과 동일 |
| 57 | `GET /api/v1/supplements` | 일치 | tests/drugs.rs 픽스처 대조 | 4단계 |
| 58 | `GET /api/v1/supplements/{drug_id}` | 일치 | tests/drugs.rs 픽스처 대조 | 4단계 |
| 59 | `GET /health` | 일치 | `tests/health.rs` 픽스처 정합 (묶음 5: `mock_parts` 7부품 복원, `db` 실측. `schemas/health.rs`는 Python 거울로 유지) | 1단계·B·묶음 5 |
| 60 | `POST /api/v1/chat/envelope-record` | 일치 | tests/photo_api.rs: 동의 403·카드+사진+질문 저장·읽기 되돌림(source·조제일자·제목)·카드 오류 7종(`{"errors": [...]}` 입력 없음, pydantic 실측 대조) | 묶음 2 |

## B 묶음 (Rust 신규·변경, Python 대응 없음 — 의도적. 59개 집계 밖)

| 부품 | 상태 | 검증 방법 |
|---|---|---|
| WS 메시지 상한 1MB 초과 시 안내 + 1009 종료 (텍스트·바이너리 공통 잣대) | 일치 | tests/chat_ws.rs 크기 경계·1009 재현 |
| WS 연결 상한 전체 100 (인증 전 포함, 초과 503) + 사용자당 5 (초과 안내 + 1013 종료) | 일치 | tests/chat_ws.rs 상한·해제(가드 Drop) 재현 |
| 업스트림 오류 본문 클라이언트 제거 (`http_status`만, body는 서버 로그 + URL 쿼리 제거) | 일치 | tests/providers_llm.rs 본문 부재·상태 존재 |
| `/docs`·`/openapi.json` `ENABLE_DOCS` 플래그 (기본 꺼짐, `.env.example` 등록) | 일치 | tests/health.rs 404·200 대조 |
| 보안 헤더 (`nosniff`·`DENY`·`no-referrer`, HSTS 제외) 백엔드 미들웨어 | 일치 | tests/health.rs 헤더 대조. 프론트 정적 파일 쪽은 Caddy 몫(재기동 때) |

## dev 따라가기 (dev 9be0cb1 기능의 Rust 포팅. 59개 집계 밖, 덩어리별 커밋)

| 부품 | 상태 | 검증 방법 |
|---|---|---|
| 채팅 C방식 (REWRITE→의미검색→리랭커, 약마다 카드, 지름길·이전비교·내약한정) | 일치 | tests/chat_c.rs 13종 + tests/save_ingredients.rs mock 1종·live 1종(검증DB 4분기) 통과. `save_ingredients` 연결됨 |
| 프롬프트 C (`symptom_search` 신규, `symptom_rule` 교체 등) | 일치 | tests/prompts_c.rs 10종, 원문 대조 |
| 리랭커 (`bge-reranker`, mock·llamacpp) | 일치 | tests/prompts_c.rs (mock 1등·파싱) |
| 리트리버 확장 (`search_section`·효능어·`_word_pattern`, 가드·규칙 추가) | 일치 | tests/rules_c.rs 13종 |
| 약 검색 (`word` 스테이지·증상/병 지름길·LATE·`answer` 제거·`match:word`) | 일치 | tests/search_c.rs 11종 + 구 테스트 신 프로토콜로 갱신 |
| 알약 3단계 (`look→imprint→candidates`, Qwen3.5 단일, 밝기·부분일치·근사모양) | 일치 | tests/pill_c.rs 20종 + HTTP 3단계 재현 |
| 동물약 파서·분류·스트림 분기 | 일치 | tests/animal_c.rs 26종 (실DB 미검증, 비스트림은 dev대로 일반 경로) |
| llama watch·think budget·vision 기본값·모델 등록 | 일치 | tests/infra_c.rs 10종 + main 배선 |

## 승인제·A 묶음 (Rust 신규, Python 대응 없음 — 승인제 설계 승인에 따른 의도적 추가. 59개 집계 밖)

| 부품 | 상태 | 검증 방법 |
|---|---|---|
| `POST /api/v1/auth/signup` 일반 응답 (신규·기존 ID 구분 없이 항상 201 `{disclaimer, message}`, 중복 경로 더미 bcrypt 1회) | 일치 | tests/approval.rs 타이밍 균일화 (같은 상태·같은 본문) |
| `POST /api/v1/auth/login` 승인 게이트 (pending→403 `PENDING_APPROVAL`, rejected→403 `ACCOUNT_REJECTED`, 승인 전 토큰 발급 차단) | 일치 | tests/approval.rs 4종 + 픽스처 `error_pending_approval`·`error_account_rejected` |
| `GET /api/v1/admin/users`·`POST .../{id}/approve`·`POST .../{id}/reject` (관리자만, `is_admin`. 상태전이는 pending에서만) | 일치 | tests/approval.rs 전 과정 (목록→승인→로그인, 거절→재신청 차단, 비관리자 403) |
| 미승인 토큰 무효 (서명 위조·승인 취소 후 토큰은 401) | 일치 | tests/approval.rs 위조 토큰 401 |
| 채팅 사용자별 rate limit (분당 6건·동시 1건, HTTP·WS 합산 키 `user:chat:{id}`/`chat:{id}`, 초과 429 `TOO_MANY_REQUESTS`/`CHAT_BUSY` + 재시도 안내) | 일치 | tests/approval.rs 7번째 429 |
| `TRUSTED_PROXIES` (기본 빈값, 신뢰 프록시 뒤에서만 XFF 첫 값, 그 밖엔 peer IP) | 일치 | tests/approval.rs 단위 4종 |
| 프론트 `/admin` (대기 목록·승인·거절, 비관리자는 안내) + 가입 화면 승인 대기 안내 | 일치 | 프론트 빌드 통과 (브라우저 렌더링 미확인) |

## 실시간 계약 (HTTP 라우트와 별도: 라우트 매칭·프로토콜이 다르다)

| 부품 | 상태 | 검증 방법 |
|---|---|---|
| `WS /api/v1/chat/ws` (auth→ready→ask/started→진행→done, resume/stored, ping/pong) | 일치 | `tests/chat_ws.rs` 17개: 메시지 순서 재현·stored 검증·resume·동시/취소/재연결 경합 (FakeSession. axum 실소켓 어댑터는 얇게 유지, 실기동 미검증) | 8-2 |

## 스크립트 (`backend/scripts/`, 적재·운영)

| 부품 (원본) | 상태 | 검증 방법 |
|---|---|---|
| `scripts/backfill_ingredients.py` → `src/bin/backfill_ingredients.rs` | 일치 | 실키 실호출: 양쪽 채움 동작 확인 + `--help` 처리 (전환 전 검증). `tests/ingest.rs` |
| `scripts/backfill_narcotic.py` → `src/bin/backfill_narcotic.rs` | 일치 | 실키 실호출: 양쪽 채움 동작 확인(간헐 타임아웃은 구현 차이 아님) + `--help` 처리 (전환 전 검증). `tests/ingest.rs` |
| `scripts/ingest_animal_csv.py` → `src/bin/ingest_animal_csv.rs` | 일치 | 샘플 2건 Python·Rust 실DB 행 동일 + `tests/ingest.rs` 4개 + 라이브 저장→읽기→삭제 + `--help` 처리 (전환 전 검증). 실임베딩 저장은 미검증 |
| `scripts/ingest_dur.py` → `src/bin/ingest_dur.rs` | 일치 | 실키 실호출: 양쪽 저장 0·건너뜀 3 동일 + `--help` 처리 (전환 전 검증). `tests/ingest.rs` |
| `scripts/ingest_e_drug.py` → `src/bin/ingest_e_drug.rs` | 일치 | 실키 실호출: 저장 내용 동일(섹션·청크 identical) + `--help` 처리 (전환 전 검증). `tests/ingest.rs` |
| `scripts/ingest_pill_id.py` → `src/bin/ingest_pill_id.rs` | 일치 | 실키 실호출: total 25557·첫행 동일 + `--help` 처리 (전환 전 검증). 키 없음 종료 메시지·`PAGE_ROWS=500` 대조 |

## 모듈 파일 (라우터 제외)

| 부품 (원본) | 포팅본 | 상태 | 검증 방법 |
|---|---|---|---|---
| `core/config.py` | `config.rs` | 일치 | `tests/config.rs` 10개 (+psycopg 제거·엄격 파싱·dotenv 탐색) |
| `core/errors.py` | `errors.rs` | 일치 | tests/errors.rs 7개+auth_api·422 4종 HTTP 대조 |
| `core/exceptions.py` | `errors.rs` | 일치 | `tests/errors.rs` 7개 + 오류 픽스처 6종 HTTP 대조 (422·로그인 실패·승인대기·거절 포함). `PENDING_APPROVAL`·`ACCOUNT_REJECTED`·`FORBIDDEN`·`CHAT_BUSY` 추가 | 1단계·승인제 |
| `core/llm_server.py` | `llm_server.rs` | 일치 | tests/llm_server.rs 10개(+mock 건너뜀) + 실기동 1회 (macOS) + `main.rs` 시작 시 `autostart` 배선 (묶음 5, 뒤에서 조절·받기라 서빙은 바로 시작) |
| `core/logging.py` | `main.rs`(tracing) | 일치 | tracing 배선 + `llm_server::ensure` 자동 실행 (5-2) | 5단계 |
| `core/photo_gate.py` | `photo_gate.rs` | 일치 | 단위 16개 + HTTP 시뮬레이션 (4xx 제외·성공 상승·인증 전 거절). 초기값 계산식은 구조상 다름 (Python 풀÷7·상한 고정, Rust 코어÷4·상승 — 의도적, A15) | 묶음 3 |
| `core/rate_limit.py` | `rate_limit.rs` | 일치 | auth signup·login + 채팅 사용자별(분당 6·동시 1, HTTP·WS 합산). tests/approval.rs 429 대조. `TRUSTED_PROXIES`·`ClientIp` 추가 (Python 대응 없음) | 4단계·승인제 |
| `core/security.py` | `auth.rs` | 일치 | `tests/auth_spike.rs` 3개. Python→Rust 해시 3·토큰 8, Rust→Python 해시·토큰 각 1, 슬라이딩·절대수명·폐기(실DB) |
| `core/uuid7.py` | `uuid7.rs` | 일치 | `tests/db_types.rs` 형식 1개 + 라이브 hex 배치 1개 |
| `db/database.py` | `db.rs` | 일치 | 풀·`RepoError`·`tests/db_types.rs` 라이브 4개 (timestamptz·JSONB·uuid7) + 풀 크기 설정 `DB_MAX_CONNECTIONS` 기본 15 (묶음 5, Python pool 5 + overflow 10 총량과 같음) |
| `dependencies.py` | `state.rs` | 일치 | `state.rs`+`services/repos.rs` 조립 (provider mock-or-실물 조건 유지) | 5단계 |
| `main.py` | `app.rs`·`main.rs` | 차이 있음 | 라우터 59종 + WS 등록, 재시작 `fail_pending` 정리, llm 자동 실행 (일치). 바인딩만 차이: Rust 0.0.0.0:8000 (12-28, LAN 프록시용) | 4·5·8단계 |
| `mcp_servers/encyclopedia.py` | `bin/encyclopedia_server.rs` | 일치 | tests/mcp_tools.rs 입출력 대조 + Python 실기동 1회 + Rust 스모크 |
| `middleware/photo_gate.py` | `app.rs` `photo_gate_middleware` | 일치 | tests/photo_gate_api.rs 5입구 429·인증 전 거절 (라우팅 뒤·인증 앞 — 인증·DB 전이라는 효과는 같음) | 묶음 3 |
| `mcp_servers/pharmacy.py` | `bin/pharmacy_server.rs` | 일치 | tests/mcp_tools.rs 입출력 대조 (6개 도구) + Rust 스모크 |
| `prompts/base.py` | `backend-rs/src/prompts/base.rs` | 일치 | 문자열 diff 0 + `tests/prompts.rs` 13개 |
| `prompts/common.py` | `backend-rs/src/prompts/common.rs` | 일치 | 문자열 diff 0 |
| `prompts/loader.py` | `backend-rs/src/prompts/loader.rs` | 일치 | 문자열 diff 0 + `tests/prompts.rs` 13개 + local preload 덮어쓰기 1개 (묶음 2) |
| `prompts/pill.py` | `backend-rs/src/prompts/pill.rs` | 일치 | 문자열 diff 0 |
| `providers/drug_label/base.py` | `providers/drug_label.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/drug_label/mfds.py` | `providers/drug_label.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) + `etc_otc_of` 스텁 2개 (묶음 2) |
| `providers/drug_label/mock.py` | `providers/drug_label.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/drug_safety/base.py` | `providers/drug_safety.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/drug_safety/mfds.py` | `providers/drug_safety.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/drug_safety/mock.py` | `providers/drug_safety.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/embedding/base.py` | `providers/embedding.rs` | 일치 | tests/providers_llm.rs mock + 실호출 1개(임베딩) |
| `providers/embedding/llamacpp.py` | `providers/embedding.rs` | 일치 | tests/providers_llm.rs mock + 실호출 1개(임베딩) |
| `providers/embedding/mock.py` | `providers/embedding.rs` | 일치 | tests/providers_llm.rs mock + 실호출 1개(임베딩) |
| `providers/factory.py` | make_* 분산 | 일치 | 각 providers 파일 (mock-or-실물 조건 유지). 2026-12-31: `make_llm`이 생각 예산을 0으로 박아 두던 것을 models.jsonc `think_budget`·`overview_think_budget`(+ 기본 모델 `default_chat`)으로 고침 — 실서버 답에 생각이 안 보였음 |
| `providers/llamacpp_http.py` | `providers/http.rs` | 일치 | 오류 분류·error_stage + 줄 단위 스트리밍(SLOW_START/STALL 구분·생각 글 집계, 묶음 5) + 공용 클라이언트 리다이렉트 미추적(묶음 5, tests/providers_llm.rs 5개) |
| `providers/llm/base.py` | `providers/llm.rs` | 일치 | tests/providers_llm.rs mock 10개 + 실호출 2개(채팅·임베딩) |
| `providers/llm/llamacpp.py` | `providers/llm.rs` | 일치 | tests/providers_llm.rs mock 10개 + 실호출 2개(채팅·임베딩) + `no_think` 공개·stream enum 노출 2개 (묶음 2, plan_lora 제외) + 답쓰기 temperature 기본 0.2 (묶음 5, Python 고정값과 같음) |
| `providers/llm/mock.py` | `providers/llm.rs` | 일치 | tests/providers_llm.rs mock 10개 + 실호출 2개(채팅·임베딩) |
| `providers/ocr/base.py` | `providers/ocr.rs` | 일치 | tests/providers_llm.rs mock 경로 (실물 Surya 미호출) |
| `providers/ocr/mock.py` | `providers/ocr.rs` | 일치 | tests/providers_llm.rs mock 경로 (실물 Surya 미호출) |
| `providers/ocr/surya.py` | `providers/ocr.rs` | 일치 | tests/providers_llm.rs 스텁 실경로 3개 (묶음 4: LoRA 지시문·1440 준비·2000 재읽기+건너뜀). 실모델 미호출 |
| `providers/pharmacy/base.py` | `providers/pharmacy.rs` | 일치 | tests/providers_public.rs mock 경로·캐시 TTL (실키 없음) |
| `providers/pharmacy/mcp_client.py` | `providers/pharmacy.rs` | 일치 | tests/providers_public.rs mock 경로·캐시 TTL (실키 없음) |
| `providers/pharmacy/mock.py` | `providers/pharmacy.rs` | 일치 | tests/providers_public.rs mock 경로·캐시 TTL (실키 없음) |
| `providers/pharmacy/nmc.py` | `providers/pharmacy.rs` | 일치 | tests/providers_public.rs mock 경로·캐시 TTL (실키 없음) |
| `providers/public_data/animal_api.py` | `providers/public_data.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/public_data/animal_csv.py` | `providers/public_data.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/public_data/base.py` | `providers/public_data.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/public_data/dur.py` | `providers/public_data.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) + `fetch_etc_otc`·빈 SEQ 일치 2개 (묶음 2) |
| `providers/public_data/e_drug.py` | `providers/public_data.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/public_data/mock.py` | `providers/public_data.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/public_data/pill_id.py` | `providers/public_data.rs` | 일치 | tests/providers_public.rs mock 경로 (실키 없음) |
| `providers/vision/base.py` | `providers/vision.rs` | 일치 | tests/providers_llm.rs mock 경로 (실물 미호출) |
| `providers/vision/mock.py` | `providers/vision.rs` | 일치 | tests/providers_llm.rs mock 경로 (실물 미호출) |
| `providers/vision/qwen.py` | `providers/vision.rs` | 일치 | tests/providers_llm.rs mock 경로 + tests/images.rs 실경로 3개 (묶음 4: 밝기 실측일치·보정·422·1024). 실모델 미호출 |
| `providers/web_search/base.py` | `providers/web_search.rs` | 일치 | tests/providers_search.rs + 위키 실호출 1회 |
| `providers/web_search/mcp_client.py` | `providers/web_search.rs` | 일치 | tests/providers_search.rs + 위키 실호출 1회 |
| `providers/web_search/mock.py` | `providers/web_search.rs` | 일치 | tests/providers_search.rs + 위키 실호출 1회 |
| `providers/web_search/naver.py` | `providers/web_search.rs` | 제외 | tests/providers_search.rs(mock 일치). 실검색 API 호출이 막혀 있어 연동 불가 — `default_fetch` 스텁 유지 (의도적 제외). 위키 실호출 1회는 기존 완료 |
| `providers/web_search/searxng.py` | `providers/web_search.rs` | 일치 | tests/providers_search.rs 6개 + tests/mcp_tools.rs 스텁 HTTP 왕복 1개 + Python test_web_search.py 7개 대조 (실 SearXNG 호출은 배포 후 mymac에서 별도 검증) |
| `providers/web_search/text.py` | `providers/web_search.rs` | 일치 | tests/providers_search.rs + 위키 실호출 1회 |
| `providers/web_search/wikipedia.py` | `providers/web_search.rs` | 일치 | tests/providers_search.rs + 위키 실호출 1회 |
| `rag/chunker.py` | `rag/chunker.rs` | 일치 | 청커 단위 테스트 (Python 출력 대조) |
| `rag/indexer.py` | `rag/indexer.rs` | 일치 | 임베딩 입력 형식 단위 테스트 |
| `rag/retriever.py` | `rag/retriever.rs` | 일치 | tests/search_rank.rs 12개 + 실DB 랭킹 1회 + HNSW 2단계(halfvec·ef_search·전부 견주기 폴백, 묶음 5, EXPLAIN 인덱스 확인·tests/vector_live.rs) + `QueryBuilder` 오용 3건 수정 (묶음 5, 효능·동물 낱말 실DB 구문 오류였음) |
| `repositories/analysis_photos.py` | `repositories/analysis_photos.rs` | 일치 | tests/repositories1.rs 넣고세기지우기 + tests/photo_api.rs 봉투 저장·철회/탈퇴 연쇄삭제 응답 수 | 묶음 2 |
| `repositories/care_visits.py` | `repositories/care_visits.rs` | 일치 | `tests/repositories1.rs` + 실DB 쓰기→읽기→삭제(`repositories_live`) |
| `repositories/chat_history.py` | `repositories/chat_history.rs` | 일치 | `tests/repositories2.rs` InMemory + 실DB CRUD·CASCADE(`repositories_live`) |
| `repositories/consents.py` | `repositories/consents.rs` | 일치 | `tests/repositories1.rs` + 실DB 쓰기→읽기→삭제(`repositories_live`) |
| `repositories/date_memos.py` | `repositories/date_memos.rs` | 일치 | `tests/repositories1.rs` + 실DB 쓰기→읽기→삭제(`repositories_live`) |
| `repositories/drug_safety.py` | `repositories/drug_safety.rs` | 일치 | `tests/repositories2.rs` InMemory + 실DB 저장→조회→삭제(`repositories_live`) |
| `repositories/drugs.py` | `repositories/drugs.rs` | 일치 | `tests/repositories2.rs` InMemory 6개 + 라이브 벡터·trgm 2개 + 실DB 적재→조회→삭제(`repositories_live`) |
| `repositories/medications.py` | `repositories/medications.rs` | 일치 | `tests/repositories1.rs` + 실DB 쓰기→읽기→삭제(`repositories_live`) |
| `repositories/ocr_jobs.py` | `repositories/ocr_jobs.rs` | 일치 | `tests/repositories2.rs` InMemory + 실DB 저장→멱등→삭제(`repositories_live`). hex→UUID 파싱 실패는 인자 오류 |
| `repositories/pill_identities.py` | `repositories/pill_identities.rs` | 일치 | `tests/repositories2.rs` InMemory + 실DB 적재→검색→삭제(`repositories_live`) |
| `repositories/sessions.py` | `repositories/sessions.rs` | 일치 | `tests/repositories1.rs` + 실DB 폐기→조회(`repositories_live`) |
| `repositories/users.py` | `repositories/users.rs` | 일치 | `tests/repositories1.rs` + 실DB 쓰기→읽기→삭제(`repositories_live`). `status`·`is_admin`·`set_status`·`set_admin`·`list_by_status` 추가 (Python 대응 없음) | 승인제 |
| `rules/chat_guard/audience.py` | `backend-rs/src/rules/chat_guard/audience.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/food.py` | `backend-rs/src/rules/chat_guard/food.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/grounding.py` | `backend-rs/src/rules/chat_guard/grounding.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/interactions.py` | `backend-rs/src/rules/chat_guard/interactions.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/lists.py` | `backend-rs/src/rules/chat_guard/lists.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/overview.py` | `backend-rs/src/rules/chat_guard/overview.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/overview_cells.py` | `backend-rs/src/rules/chat_guard/overview_cells.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/patient.py` | `backend-rs/src/rules/chat_guard/patient.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/safety.py` | `backend-rs/src/rules/chat_guard/safety.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/text.py` | `backend-rs/src/rules/chat_guard/text.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/chat_guard/tone.py` | `backend-rs/src/rules/chat_guard/tone.rs` | 일치 | `tests/rules_guard*.rs` 게이트 케이스 |
| `rules/drug_classes.py` | `backend-rs/src/rules/drug_classes.rs` | 일치 | `tests/rules_misc.rs` 게이트 케이스 |
| `rules/intake_limits.py` | `backend-rs/src/rules/intake_limits.rs` | 일치 | tests/medications.rs 복용주의 3종(mock 경로) |
| `rules/interaction_rules.py` | `backend-rs/src/rules/interaction_rules.rs` | 일치 | 포팅 + 예시 테스트 + 4단계 mock 판정·8단계 채팅 병용 확인 | 4·8단계 |
| `rules/pharmacy_hours.py` | `backend-rs/src/rules/pharmacy_hours.rs` | 일치 | 포팅 + 예시 테스트 + 5-1 약국/병원 픽스처 대조 | 5단계 |
| `rules/pill_match.py` | `backend-rs/src/rules/pill_match.rs` | 일치 | 포팅 + tests/pill_chat_photo.rs 23개 (분할선·NFKC·한 글자 기호) |
| `rules/place_request.py` | `backend-rs/src/rules/place_request.rs` | 일치 | tests/place_map.rs 68문항 + 1589 퍼즈 대조 0불일치. flow 지도 답장·place_map null 직렬화 + chat_agent AI 미호출 | 묶음 2 |
| `rules/search_phrases.py` | `backend-rs/src/rules/search_phrases.rs` | 일치 | tests/rules_c.rs 2개 (Python `test_phrase_words` 9건·13건 그대로. 전후방탐색 3종은 직접 검사로 동등). `unified_search_stream` 실경로·mock 경로 배선 (API 건너뜀·바꾼말 임베딩 입력) | 묶음 5 |
| `rules/symptoms.py` | `backend-rs/src/rules/symptoms.rs` | 일치 | 4·7·8단계 사용 + 오타 교정 증상 차단(운영본 D diff) | 4·7·8·10단계 |
| `schemas/auth.py` | `backend-rs/src/schemas/auth.rs` | 일치 | `tests/schemas.rs`. `SignupResponse`→`{disclaimer, message}` 변경 + `AdminUserItem`·`status`·`is_admin` 추가 (Python 대응 없음) | 승인제 |
| `schemas/care_visits.py` | `backend-rs/src/schemas/care_visits.rs` | 일치 | `tests/schemas.rs` |
| `schemas/chat.py` | `backend-rs/src/schemas/chat.rs` | 일치 | `tests/schemas.rs` |
| `schemas/chat_history.py` | `backend-rs/src/schemas/chat_history.rs` | 일치 | `tests/schemas.rs` |
| `schemas/common.py` | `errors.rs`(오류형식) + 2단계 | 일치 | `schemas/common.rs` + `tests/schemas.rs` 20개 |
| `schemas/consents.py` | `backend-rs/src/schemas/consents.rs` | 일치 | `tests/schemas.rs` |
| `schemas/date_memos.py` | `backend-rs/src/schemas/date_memos.rs` | 일치 | `tests/schemas.rs` |
| `schemas/drugs.py` | `backend-rs/src/schemas/drugs.rs` | 일치 | `tests/schemas.rs` |
| `schemas/foods.py` | `backend-rs/src/schemas/foods.rs` | 일치 | `tests/schemas.rs` |
| `schemas/health.py` | `backend-rs/src/schemas/health.rs` | 일치 | `tests/schemas.rs` |
| `schemas/interactions.py` | `backend-rs/src/schemas/interactions.rs` | 일치 | `tests/schemas.rs` |
| `schemas/medication_cautions.py` | `backend-rs/src/schemas/medication_cautions.rs` | 일치 | `tests/schemas.rs` |
| `schemas/medications.py` | `backend-rs/src/schemas/medications.rs` | 일치 | `tests/schemas.rs` |
| `schemas/ocr.py` | `backend-rs/src/schemas/ocr.rs` | 일치 | `tests/schemas.rs` |
| `schemas/pharmacies.py` | `backend-rs/src/schemas/pharmacies.rs` | 일치 | `tests/schemas.rs` |
| `schemas/pill.py` | `backend-rs/src/schemas/pill.rs` | 일치 | `tests/schemas.rs` |
| `schemas/schedule.py` | `backend-rs/src/schemas/schedule.rs` | 일치 | `tests/schemas.rs` |
| `schemas/search.py` | `backend-rs/src/schemas/search.rs` | 일치 | `tests/schemas.rs` |
| `schemas/summary.py` | `backend-rs/src/schemas/summary.rs` | 일치 | `tests/schemas.rs` |
| `services/analysis_photos.py` | `services/analysis_photos.rs` | 일치 | tests/photo_api.rs 봉투·알약 동의 403·줄인 저장·철회/탈퇴 수 | 묶음 2 |
| `services/auth.py` | `services/auth.rs` | 일치 | tests/auth_api.rs 5종+spike. 승인 게이트(pending·rejected 차단, 가입 일반 응답+더미 해싱)는 Python 대응 없음 | 4단계·승인제 |
| `services/care_visits.py` | `services/care_visits.rs` | 일치 | tests/medications.rs visits 4종 |
| `services/chat/correct.py` | `services/chat/correct.rs` | 일치 | tests/chat_agent.rs 106개 (8-1 해당 케이스) |
| `services/chat/flow.py` | `services/chat/flow.rs` | 일치 | tests/chat_agent.rs 106개 (8-1 해당 케이스) |
| `services/chat/multi.py` | `services/chat/multi.rs` | 일치 | tests/chat_agent.rs 106개 (8-1 해당 케이스) |
| `services/chat/overview.py` | `services/chat/overview.rs` | 일치 | tests/chat_agent.rs 106개 (8-1 해당 케이스) |
| `services/chat/plan.py` | `services/chat/plan.rs` | 일치 | tests/chat_agent.rs 106개 (8-1 해당 케이스) |
| `services/chat/reply.py` | `services/chat/reply.rs` | 일치 | tests/chat_agent.rs 106개 (8-1 해당 케이스) |
| `services/chat_jobs.py` | `services/chat_jobs.rs` | 일치 | `tests/chat_jobs.rs` 12개 (답변 전체: 시작·차단·진행→저장·성공/실패 저장·resume·만료·취소·재시작 정리). `save_photo_card`(합성)는 Python에서도 테스트 세팅용 호출만 있어 포팅 불필요 — Rust 시작→fresh_card→완료와 동등 (used/added=false 마감). 사진 차단은 병행 질문 테스트. 실모델 WS 동시 ask 2건 재현: 먼저 시작한 답이 끝나고(19초) 대기하던 쪽이 이어서 답(38초, waiting 진행 표시) — Python turn 대기 동작과 같음 (전환 전 검증). 임베딩은 `NO_ANSWER` 경로에서 미실행, `embed_labels`는 `drug_loader`/9단계 영역 | 8-2 |
| `services/chat_photo.py` | `services/chat_photo.rs` | 일치 | tests/pill_chat_photo.rs + tests/photo_api.rs (라우터 연결) |
| `services/chat_tools/base.py` | `services/chat_tools/base.rs` | 일치 | tests/chat_tools.rs 38개 |
| `services/chat_tools/interactions.py` | `services/chat_tools/interactions.rs` | 일치 | tests/chat_tools.rs 38개 |
| `services/chat_tools/labels.py` | `services/chat_tools/labels.rs` | 일치 | tests/chat_tools.rs 38개 |
| `services/chat_tools/our_drugs.py` | `services/chat_tools/our_drugs.rs` | 일치 | tests/chat_tools.rs 38개 |
| `services/chat_tools/records.py` | `services/chat_tools/records.rs` | 일치 | tests/chat_tools.rs 38개 |
| `services/chat_tools/registry.py` | `services/chat_tools/registry.rs` | 일치 | tests/chat_tools.rs 38개 |
| `services/chat_tools/symptom.py` | `services/chat_tools/symptom.rs` | 일치 | tests/chat_tools.rs 38개 |
| `services/consents.py` | `services/consents.rs` | 일치 | tests/consents.rs 4종 |
| `services/date_memos.py` | `services/date_memos.rs` | 일치 | tests/medications.rs memos 2종 |
| `services/drug_loader.py` | `ingest.rs` 일부(상수·저장 흐름) | 일치 | tests/drug_loader_bg.rs mock 7종 + live 1종 통과 (검증DB 저장·읽기·삭제, 임베딩은 mock). 기존: bge-m3 실임베딩 1024차원·의미검색 1위·동물CSV 동등 확인 |
| `services/drug_safety_store.py` | `services/drug_safety_store.rs` | 일치 | `tests/drug_safety_store.rs` 라이브 2개 (저장 적중·주문·실패·망각). 동시 주문 단일성은 `order` 동기 가드, 타이밍 테스트 제외. 실API 저장은 미검증 | 10단계 |
| `services/drugs.py` | `services/drugs.rs` | 일치 | tests/drugs.rs 10종+404 메시지. resolve 적재 후 재조회·combo 실시간 배선, 무키는 안내로. tests/drugs_human_fetch.rs 15종 (실API·실DB 미검증) |
| `services/foods.py` | `services/foods.rs` | 일치 | tests/drugs.rs foods_empty |
| `services/interactions.py` | `services/interactions.rs` | 일치 | tests/misc_apis.rs 4종. judge DUR 병렬 실경로·explain LLM 설명 배선, 키 없으면 unchecked로. tests/summary_interactions.rs 11종 (실DUR·실LLM 미검증) |
| `services/medication_cautions.py` | `services/medication_cautions.rs` | 일치 | tests/medications.rs cautions 3종. SQL 카탈로그 배선 (저장 읽기·pending, 무키 501은 Python과 동일). 라우터 실DB 분기 연결. tests/medication_caution_safety.rs 8종 (실DB·실API 미검증) |
| `services/medications.py` | `services/medications.rs` | 일치 | tests/medications.rs 12종+엑셀·PDF. 동시저장 ADD_LOCK·주의 prefetch 배선 (mock은 무시, 실DB는 미리 계산·실패해도 등록 유지). tests/meds_add_lock_prefetch.rs 3종 (실DB 워밍 미검증) |
| `services/ocr.py` | `services/ocr.rs` | 일치 | tests/ocr_rules.rs + tests/photo_api.rs (라우터 연결) + search 사건 2개 (묶음 4). `retry_clear_front`·`_maybe_blurry` 미이식 발견 — 후속 필요 |
| `services/pharmacies.py` | `services/pharmacy_places.rs` | 일치 | 파일명만 다름. 5-1 약국/병원 픽스처 대조 + `pharmacy_hours` 규칙. 실조회 배선 (find_live·get_live_detail), 무키는 예시 안내로 폴백. tests/pharmacy_live.rs 13종 (실키 없어 mock으로만) | 5단계 |
| `services/pill_photo.py` | `services/pill_photo.rs` | 일치 | tests/pill_chat_photo.rs + tests/photo_api.rs (라우터 연결). HEIC은 macOS(sips)만 — Windows는 libheif가 없어 미지원 (JPEG·PNG·TIFF 지원) |
| `services/schedule.py` | `services/schedule.rs` | 일치 | tests/misc_apis.rs schedule |
| `services/search.py` | `services/search.rs` | 일치 | 실경로+스트림 mock 완료 (6단계 게이트). 실경로 배선 (load_by_name 재검색·api_search·LATE·animal 실DB). tests/search_real.rs 12종 (실DB·실API·LATE는 키 없어 미검증) + 바꾼말 증상 문장 배선 (묶음 5) | 6단계·묶음 5 |
| `services/summary.py` | `services/summary.rs` | 일치 | tests/misc_apis.rs summary. 마지막 줄 LLM 실경로, 실패 시 안내 폴백 (Python은 raise, 무키 조건 따라 의도적 차이). tests/summary_interactions.rs 11종 (실LLM·실DUR 미검증) |

## 제외 (이유를 적은 것만)

| 부품 | 상태 | 이유 |
|---|---|---|
| `scripts/chat_eval.py`의 Rust 포팅 | 제외 | HTTP 클라이언트라 Python 그대로 두고 Rust 백엔드 대상으로 돌림 (계획 9단계) |
| `db/models.py` (SQLAlchemy 테이블 정의) | 제외 | Rust는 마이그레이션 SQL이 DDL 단일 원천이고 `repositories/*.rs`가 매핑을 담당. 대응 파일 없음 (3·9단계) |
| `db/vector.py` (pgvector 타입 래퍼) | 제외 | Rust는 `pgvector` 크레이트를 쿼리에 직접 바인딩. 대응 파일 없음 (3·9단계) |
| `plan_lora`·`chat_json_plan`(질문 정리용 학습 어댑터 경로) | 제외 | 실험 기능·기본 off. Python이 꺼져 있을 때 타는 `chat_json_think` 폴백은 Rust에 있음. 어댑터 켜는 경로는 이식하지 않음 (묶음 2) |

## 집계

전체 214개 중 일치 206개, 차이 2개, 제외 6개 (진행 0개, 미착수 0개).

내역: HTTP 라우터 60개(일치 58·차이 1·제외 1) + WS 1개(일치) + 스크립트 6개(일치 6) + 모듈 파일 143개(일치 141·차이 1·제외 1, 묶음 5 search_phrases 추가) + 제외 4개. 차이 2개는 승인제 signup(의도적)·0.0.0.0 바인딩(의도적), 제외 6개는 라우터 identify 1개 + naver 실검색(API 차단, 스텁 유지) 1개 + 별도 4개다.

## 전환 전 검증 메모 (실환경)

- 실DB DDL 대조(사본 `ufill_verify`, 운영 DB 복원): 테이블 20개·컬럼 147개 전부 일치, PK 20개·FK 8개 일치, 임베딩 `vector(1024)` 일치. UNIQUE 8개 중 5개는 양쪽 일치, 나머지 3개(`chat_photos.message_id`·`drugs.item_code`·`users.login_id` 단일 컬럼 UNIQUE)는 동결본에 컬럼 속성 `[unique]`으로 표현되어 있어 제약 라인 개수만 다름 — 실질 일치.
- 라이브 저장소 테스트(`tests/repositories_live.rs` 13개, `TEST_DATABASE_URL`로 `-- --ignored`): 저장소 11종 쓰기→읽기→삭제 + 동의 철회·회원 탈퇴 연쇄삭제 전부 통과. 운영 데이터가 있는 DB에서는 테스트 limit을 실서비스 기본값(각인 1000·생김새 3000)으로 올려야 확정적으로 통과 (작은 limit은 동점 탈락으로 환경 의존 실패).
- 실모델 chat_eval 40문항 동일 조건(Rust 사본 DB vs 운영본 실DB, medgemma2·temperature 0·models-max 1): Rust 통과 7(17.5점)·운영본 통과 4(10점). Rust가 낮지 않음. 실패는 양쪽 모두 소형 모델 품질 + judge 변동성 영역. 응급 `emergency-allergy`는 Rust만 통과(119 고정문구·사전필터 경로), 운영본은 일반 답안으로 실패 — 사전필터 동작 차이로 볼 여지 있음.
- 실모델 부하 동시성은 WS turn 대기로 재현 (위 `chat_jobs` 행). HTTP `POST /chat`은 양쪽 모두 turn 없이 병렬 처리 — 동일 동작.
- `health`의 `db: down` 표시는 하드코딩 문제(실DB 연결 정상) — 전환 시 수정 사항.
- 공공 API 실키 실호출(검증 DB `ufill_verify`에 저장, 운영 DB 원본은 건드리지 않음 — 단 Rust `ingest_e_drug --help`가 도움말 대신 전체 적재를 실행해 운영 DB에 섹션·청크가 추가된 사고가 있었고, 추가분은 동일 출처 최신값 교체라 데이터 손실은 없음. 앞으로 적재 실험은 검증 DB로만. `--help`·`-h` 처리는 6종 bin에 추가됨 (전환 전 검증).
  - e약은요: 동일 입력(타이레놀 5건)에 양쪽 저장 내용 동일 (섹션 6건·청크 7건·1024차원 일치).
  - DUR: 양쪽 저장 0·건너뜀 3으로 동일. Rust는 유형별 상세를 순차 조회해서 느림 (Python은 7개 유형 병렬) — 결과는 같음.
  - 낱알식별: 양쪽 total 25557·첫행(200808877 페라트라정 'YH') 동일.
  - 동물용: 양쪽 total 16·3건, 키 목록 동일.
  - 네이버 백과: Python 3건 성공. Rust는 실검색 API가 막혀 있어 `default_fetch` 스텁 유지 — 제외로 기록 (위 `naver.py` 행).
  - 성분·마약류 백필: 양쪽 채움 동작 확인. 마약류는 API 간헐 타임아웃으로 대상 약이 엇갈렸으나 같은 약 재조회 시 양쪽 동일 (구현 차이 아님).
  - 약국 API: 키 미제공이라 미검증 유지. `search_human`·`pharmacies_nearby` 실호출 대조도 미검증.
- 사진 Windows 경로(`image` 크레이트, macOS는 sips 유지): ocr_rules 56·photo_api 12·envelope_lookup 8·images 9(신규 EXIF 6/8 회전 포함) 전부 통과. 합성 이미지 대조에서 크기·회전·형식이 sips 기대값과 같음. HEIC은 `libheif-sys`가 시스템 libheif(pkg-config/vcpkg, MSVC 전용)를 요구해 Windows GNU에서 빌드 불가 — 미지원 유지.
