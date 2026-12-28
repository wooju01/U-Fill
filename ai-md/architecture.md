# 구조

## Backend (`backend/app/`)

요청 흐름: **routers → services → (repositories · providers · rules)**

| 폴더 | 역할 | 의존해도 되는 것 |
|---|---|---|
| `routers/` | HTTP 경로. API 하나당 파일 하나. 요청 검증 후 서비스 호출만. 사진 업로드 검사는 `_image.py` 공통 | FastAPI, services, schemas, dependencies |
| `dependencies.py` | `Settings.is_mock(part)`(`MOCK_LLM`·`MOCK_EMBEDDING`·`MOCK_DRUG_DB`·`MOCK_WEB`·`MOCK_OCR`·`MOCK_PHARMACY`, 적지 않으면 실제)에 따라 provider·repository 구현을 골라 라우터에 주입. 약 봉투 분석의 공공 API 조회(`envelope_lookup_dep`, 허가정보 → DUR → e약은요 순서, 한 사진에 합쳐서 최대 60초)도 여기 | 전부 |
| `services/` | 기능 로직. **순수 함수**, 필요한 것은 인자로 받음. AI 채팅은 폴더 둘: `chat/`(`plan` 도구 고르기·힌트·AI 생각·계획 고쳐 묻기·힌트 보는 폴백 → `correct` 오타 교정 재호출 → `reply` 답 받기·다듬기 → `overview` 항목별 정리·일반 건강 정보 → `multi` 여러 약 질문 → `flow` 전체 흐름 `chat_events`), `chat_tools/`(`base` ToolContext·ToolResult → `labels` 식약처·백과사전 → `our_drugs` 우리 약 검색 → `records` 내 약·내 기록 → `interactions` 병용 확인 → `symptom` 증상으로 약 찾기 → `registry` 도구 목록·`run_tool`). 모듈은 앞 모듈만 쓰고, 바깥은 `from app.services.chat import …` 그대로 | schemas, rules, prompts, repositories·providers의 *인터페이스* |
| `repositories/` | DB 읽기·쓰기. Protocol + 메모리 구현 + SQL 구현. `pill_identities.py`는 낱알식별 정보(품목일련번호로 upsert, 각인 pg_trgm 유사도·모양·색 거르기), `drugs.py`는 약 목록·상세 + 비슷한 제품명 찾기(약 봉투 이름 제안, pg_trgm + 자음·모음 비교 `closest_by_letters`) + e약은요 적재 저장, `chat_history.py`는 AI 채팅 대화방·메시지(질문, 답 pending/done/error)·채팅에 올린 사진(`chat_photos`, 줄인 JPEG), `medications.py` + `care_visits.py`는 심평원 PDF 가져오기(투약·진료 분리) 저장 | db, schemas |
| `rules/` | 판정 (알약 사진 일치도 `pill_match.py`(각인·모양·색·분할선·제형 점수, 다시 받기 기준), DUR 조합 경고 `interaction_rules.py` — 실제는 DUR 결과로 `find_taboo_hits`·`find_group_duplicates` + 성분으로 같은 성분 중복 `find_same_ingredients`, 규칙 목록 판정은 mock 예시용, 하루 용량·투여기간 판정 `intake_limits.py`(내 정보 '복용 주의'), 채팅 안전 규칙 `chat_guard/`(모듈 `text` 글자 도구 · `safety` 응급·숫자·단정 · `tone` 말투·문단 · `lists` 요약·나열 줄이기 · `audience` 수의사·임의 중단·약 이름 · `grounding` 근거 없는 나열·심한 부작용 · `patient` 의사용→환자용 · `overview_cells`·`overview` 항목별 정리 · `interactions` 병용 경고 · `food` 음식, 바깥에서는 `from app.rules.chat_guard import …` 그대로), 증상 → 효능 낱말·약 고르기 `symptoms.py`, 약 분류 사전·병용 질문 설명서 안전망 `drug_classes.py`). dataclass 기반 순수 함수 | 표준 라이브러리만 (rules끼리는 서로 써도 됨) |
| `providers/` | 외부 연동 (vision — 알약 사진의 각인·모양·색을 JSON으로 읽는 Qwen2.5-VL `vision/qwen.py`(프롬프트 `prompts/pill.py`), public_data의 식약처 낱알식별 정보 `pill_id.py`(전체 받기용, 각인으로 거르지 못함), llm, embedding, ocr — 약 봉투용 Surya 2.5 `ocr/surya.py`(사진 크기 맞춤·HTML → 글자 줄·글자 조각별 확신 점수 `OcrReading`, 진행 상황 `OcrProgress`가 있으면 stream으로 받으며 읽은 줄 수를 알림), public_data, drug_label — 채팅용 식약처 약 설명서 조회 `mfds.py`(의약품 제품 허가정보 → DUR → e약은요), drug_safety — 내 정보 '복용 주의' 자료 `mfds.py`(허가정보의 성분 양·마약류, DUR 성분정보의 하루 용량·투여기간 기준, 약을 등록할 때 `services/drug_safety_store.py`가 뒤에서 받아 `drug_safety_lookups`에 저장), web_search — MCP 클라이언트 `mcp_client.py`, 네이버 지식백과 `naver.py`, 위키백과 `wikipedia.py`, 공통 글자 처리 `text.py`). `base.py` 인터페이스 + `mock.py` + 실제 구현 자리 | schemas, core/exceptions |
| `prompts/` | 채팅 모델별 프롬프트 묶음(`ChatPrompts`) = 공통 프롬프트 `common.py`(모든 모델이 같이 씀: 안전 지시·해요체·계획 규칙·칸 정의) + 모델별 세부 프롬프트 `<모델>.py`(`build_prompts`로 공통과 다른 것만 덮어씀, 화면 이름 `label`). 지금은 `medgemma.py`(MedGemma 4B: 계획 결과 400자, 끝 지시)·`medgemma2.py`(MedGemma 2 E4B)·`lfm3.py`(LiquidAI LFM3-VL-2B, 시험 중 — 공통 그대로). `CHAT_MODEL`로 고르고(`dependencies.prompts_dep`), 등록 안 된 모델이면 채팅이 오류(PROMPTS_NOT_FOUND)를 냄 — 다른 모델용 프롬프트를 그대로 쓰지 않도록 | 표준 라이브러리만 |
| `mcp_servers/` | 우리가 만든 MCP 서버. 지금은 `encyclopedia.py`(도구 `search_encyclopedia`·`suggest_drug_names`(오타 이름 제안), `WEB_SEARCH_PROVIDER`로 네이버·위키백과 선택)와 `pharmacy.py`(약국/병원 찾기 F13, 도구 `list_pharmacies_in_area`·`list_hospitals_in_area`(시·군·구 전체, 백엔드가 6시간 기억)·`search_nearby_pharmacies`·`search_nearby_hospitals`(지금 문 연 곳만)·`get_pharmacy_detail`·`get_hospital_detail`, 국립중앙의료원 API `providers/pharmacy/nmc.py`, 키가 준비되지 않았으면 예시). 백엔드가 요청마다 stdio로 띄움 | providers, core |
| `rag/` | 청크 분할, 인덱싱, 검색기 (mock / pgvector 자리) | providers, schemas |
| `schemas/` | Pydantic 요청·응답 모델. 성공 응답은 모두 `ApiResponse`(disclaimer 포함) 상속 | pydantic |
| `db/` | 엔진, SQLAlchemy 모델, pgvector 컬럼 | sqlalchemy |
| `core/` | 설정(.env), 표준 오류, 로깅. `llm_server.py`는 llama 서버 자동 실행(AI를 실제로 쓸 때)·상태·끄기. `exceptions.py`는 FastAPI 비의존(오류에 단계·모델·상황을 붙이는 `add_context`·`error_stage` — AI·임베딩 호출은 서비스에서 `with error_stage("단계")`로 감쌈). `Settings.is_mock(part)`로 부분별 mock 판단 | - |

AI 채팅 흐름(F07, 화면은 `WS /api/v1/chat/ws`): ① 연결 후 첫 메시지로 `{type:"auth", token}`(브라우저 WebSocket은 헤더를 못 붙임) → `ready` ② `ask`가 오면 `services/chat_jobs.start_answer`가 질문과 빈 답(pending)을 대화 기록에 넣고 `started`(대화방·답 번호)를 보냄 ③ 답은 백그라운드 스레드(`routers/chat.ChatAnswerer._work`)가 `services/chat.chat_events`를 끝까지 돌려 만든다. 진행 상황은 작업 버퍼(`ChatJob`)에 쌓이고 순번(`seq`)을 붙여 보내며, 끝나면 최종 답·근거를 대화 기록에 채운다(done/error) ④ 연결이 끊겨도 ③은 계속되고, 화면은 `resume`(답 번호, 받은 순번)으로 이어받는다. 메모리에 작업이 없으면(끝나고 10분 지남·서버 재시작) 대화 기록의 답(`stored`)을 받는다. AI에게 넘기는 대화 기록은 서버가 DB에서 읽는다(답까지 끝난 질문·답 짝 + 지금 질문, 최근 20개). 답은 서버 전체에서 한 번에 하나씩(`ChatJobs.turn`, 기다리면 '답변 대기 중'), 식약처 설명서 저장 뒤 임베딩은 답변이 없을 때(`ChatJobs.wait_idle`). 사진(`POST /chat/photo`)은 받자마자 사진과 '분석 중' 카드를 대화 기록에 먼저 넣고(`start_photo_card`) 분석이 끝나면 채우며(`finish_photo_card`·`fail_photo_card`), 분석 중에는 그 방만 새 질문을 막고(`ChatJobs.photo_in`) 화면은 다시 열면 3초마다 대화 내용을 다시 받는다. 작업은 서버 메모리에만 있어 백엔드 프로세스가 하나일 때만 이어받을 수 있고, 서버가 다시 켜지면 만들던 답은 error로 바꾼다(`main.py` lifespan → `fail_interrupted_answers`). 증상으로 약 찾기는 에이전트 도구 `find_drugs_by_symptom`(`DrugLabelProvider.find_by_efficacy`, e약은요 `efcyQesitm`)이다. 규칙(`rules/symptoms`)은 증상 질문이면 힌트만 주고, 약 고르기·근거(`ToolResult.appendix`)·목록 밖 약 이름 거르기를 맡는다. 흐릿한 증상의 되묻기만 에이전트 앞에서 규칙이 한다. 무엇이 잡담인지는 AI가 정하고(none이면 잡담 답 `small_talk`, 길이 제한 없음), 규칙은 질문에 우리 약 이름(`chat_tools.has_our_drug`)이나 규칙 힌트가 있을 때만 약 정보 찾기로 되돌리며(정해진 안내 `OFF_TOPIC_REPLY`·건강 낱말 규칙 `off_topic_question`은 2026-12-16부터 쓰지 않음), AI가 대화에 없는 약 이름을 검색어로 지어내면 그 이름으로 찾지 않는다. WebSocket 경로는 `ws_router`로 따로 두어 전역 `current_user_dep`(헤더 토큰)를 거치지 않고 첫 메시지 토큰으로 직접 확인한다(`dependencies.verify_access_token`).

`backend/scripts/` — 일회성 작업 스크립트. `ingest_e_drug.py`: e약은요 API(`providers/public_data/e_drug.py`) → `rag/indexer.py`(청킹·임베딩) → `repositories/drugs.py`(저장). `ingest_dur.py`: DUR 품목정보 API(`providers/public_data/dur.py`) → 같은 경로. `ingest_animal_csv.py`: 동물용 약 CSV(`providers/public_data/animal_csv.py`) → 저장 후 '허가정보' 항목만 임베딩. `backfill_narcotic.py`: 이미 저장된 사람 약의 마약류 구분(`drugs.narcotic_kind`)을 허가정보(품목기준코드)로 채움(NULL만, 이어하기). `backfill_ingredients.py`: 성분(`drugs.ingredients`)이 빈 사람 약을 허가정보 → DUR 품목정보로 채움(이어하기). 항목(`drug_sections`)은 출처(`source`)별로 저장하고, 같은 출처끼리만 덮어쓴다. AI 채팅이 식약처에서 찾은 설명서도 응답 뒤에 같은 경로로 저장·임베딩한다(`services/drug_loader.save_labels`·`embed_labels`, 출처 `식약처 e약은요`·`식약처 의약품 제품 허가정보`).

검색 흐름(F06, 화면은 `/api/v1/search/stream`): 먼저 DB에서 제품명이 그대로 맞는 약을 찾아 있으면 그것을 보여 준다(DUR 정보만 있는 사람 약이 있으면 허가정보로 채워 한 번 더 보냄). 없을 때만 공공 API(사람: 의약품 제품 허가정보, 동물: 검역본부)를 부르고 먼저 응답한 API부터 저장 후 NDJSON 한 줄씩 보낸다(DB 검색 결과는 섞지 않음). 사람 약은 허가정보에 없을 때만 e약은요·DUR 목록을 동시에 이어서 찾는다. DUR 상세·임베딩은 응답 뒤 BackgroundTasks. API에서 못 찾거나 문장 검색이면 의미 검색. 아래는 일반 `/api/v1/search` 흐름 — ① 제품명 일치(ILIKE 또는 pg_trgm `word_similarity` ≥ 0.5, 오타 허용) 결과를 먼저 ② 남은 자리는 질문 임베딩과 `drug_chunks.embedding <=> 질문벡터`(코사인 거리)로 채운다. 약 하나당 결과 하나. ③ 검색 대상(`kind`: 사람/동물)을 고른다. 검색어가 띄어쓰기 없는 짧은 단어면 `services/drug_loader.py`가 공공 API에서 실시간으로 그 이름을 찾아(사람: e약은요 → DUR 품목정보, 동물: 검역본부 허가 현황 odcloud `cond[품목명::LIKE]`) 새 약을 바로 저장하고(제품명 검색에 즉시 나옴), 청킹·임베딩은 FastAPI BackgroundTasks로 돌린다. 같은 (대상, 검색어)는 10분 동안 다시 부르지 않는다. 제품명이 그대로 들어간 약이 있으면 그 약들만 보여 준다. 임베딩 입력은 `"제품명 · 항목: 본문"`, 저장 본문은 청크 원문.

핵심 규칙:
- `services/`와 `rules/`는 **FastAPI와 DB(sqlalchemy)를 import하지 않는다** — 나중에 Rust로 옮기기 쉽게.
- (2026-12-21부터 정식 방식, 처음은 실험 브랜치 `experiment/loosen-code-rules`) **AI가 판단하고 코드는 서포트한다**: 도구 고르기·답은 AI가 정하고, 코드는 자료(도구)·목록·최소한의 안전 검사(근거 없는 숫자·단정·DUR 경고·임의 중단)로 돕는다. 식약처 DUR 병용금기·효능군 같은 공식 자료의 판정은 그대로 `rules/`. 채팅 규칙 스위치는 `services/chat_tools/base.LOOSE_RULES`(기본 True, False면 예전 규칙 모드 — 되돌리기용. 테스트는 `conftest.py`가 False로 예전 규칙을 확인하고, 정식 방식은 `tests/test_chat_loose.py`가 확인). 코드 주석·decisions의 '(실험 모드)'·'(실험 브랜치)'는 이 정식 방식을 가리킨다.
- 새 외부 연동은 `providers/<이름>/base.py` + `mock.py`를 먼저 만들고 `providers/factory.py`에 연결한다.
- 채팅 모델을 바꾸면 `models.jsonc`(저장소 맨 위)의 models에 한 묶음 추가(프롬프트·서버 옵션)하고 `scripts/ensure_models.py`로 `scripts/llm-models.ini`를 다시 만든 뒤 `scripts/chat_eval.py`로 확인한다. 등록은 파일을 읽어 자동이다. 공통 문장을 바꾸면 등록된 모든 모델에 적용된다. 안전 규칙(숫자·단정·복용량 검사 등)은 `rules/`에 있어 모델과 무관하게 그대로 적용된다.
- 새 저장소는 `repositories/<테이블>.py`에 Protocol + InMemory + Sql을 두고 `dependencies.py`에 연결한다.

새 API 추가 순서: `schemas/` → `rules/`(판정이 있으면) → `services/` → `routers/` → `main.py`의 `ROUTERS` → `tests/test_<이름>.py`

## Backend Rust 포팅본 (`backend-rs/`, Python과 같은 API)

요청 흐름: **routers → services → (repositories · providers · rules)** (Python과 같음).
`src/bin/`에 적재 스크립트 6종(`ingest_*`·`backfill_*`)과 `ensure_models`가 있고, 적재 로직은 `src/ingest.rs`에 있다. `setup_db.py`·`start_llm.sh`/`.ps1`·`chat_eval.py`는 언어 무관이라 Python·셸 그대로 쓴다. 이미지 처리는 macOS `sips` 자식 프로세스라 Windows에서 안 됨 (전환 전 필수). 부품 상태는 `backend-rs/parity/ledger.md`(원장 최종: 205개 중 일치 201·진행 1·제외 3), 포팅 단계·게이트는 `RUST_PORT_PLAN.md`. Python `backend/` 삭제·실제 전환은 승인 후에만.

## Frontend (`frontend/src/`)

| 폴더 | 역할 |
|---|---|
| `api/` | 기능별 API 호출 함수. `client.js`가 fetch와 표준 오류(`ApiError`) 처리. 화면은 `../api`(index.js)에서 가져옴 |
| `constants/` | `endpoints.js`(API 경로), `routes.js`(화면 경로·메뉴), `drugs.js`(약 종류·시간대), `disclaimer.js`, `holidays.js`(달력 공휴일) |
| `hooks/` | `useApi`, `useTypewriter`(채팅 답변 타자 효과), `searchCache`(약 검색 상태 — 입력한 글자·결과·쪽·스크롤을 화면 밖에 두어 다른 메뉴에 갔다 와도 그대로이고 검색도 계속됨. 새로고침해도 sessionStorage로 남고, 로그인·로그아웃 때 지움), `useDraggable`(가운데 창을 제목 줄로 끌어 옮기기, 두 번 누르면 가운데로. 모든 창이 같이 씀), `envelopeAnalysis`(약 봉투 분석 상태를 화면 밖에 두어 다른 화면에 갔다 와도 분석이 계속되고, 결과는 탭을 닫기 전까지 sessionStorage에 남음. 로그인·로그아웃 때 지움) 등 공통 훅 |
| `router/` | 화면 라우팅 (`index.jsx`) |
| `layouts/` | `MainLayout` (헤더 메뉴 + 안내 배너 + 본문) |
| `components/common/` | 공통 UI: `DisclaimerBanner`, `Status`(Loading·ErrorMessage·PageTitle), `WarningBadge`, `Pagination`(검색 결과 번호형 쪽), `PagingControls`(`CountSelect`·`PageNav` — 내 정보 날짜 카드·심평원 가져오기 미리보기의 쪽 나누기) |
| `components/drug/` | 약 관련 UI: `DrugCard`, `DrugNameLink`(약 번호를 알면 이름을 누를 때 `DrugDetailModal` — 화면 가운데 창에 항목·병용금기, '크게 보기'는 상세 화면 새 탭), `ComboTaboos`(병용금기, 상세 화면과 창이 같이 씀), `ComboPanel`(약 검색 오른쪽 조합확인 목록, 상태는 `hooks/comboList`), `InteractionWarnings`(조합 경고 목록, 조합 확인 화면과 같이 씀) |
| `components/medication/` | 내 정보 UI: `MedCalendar`(화면 오른쪽 위에 떠 있는 달력: 약 받은 날·복용 기간·진찰 날 표시, 날짜를 누르면 그 날짜 카드가 있는 쪽으로 넘기고 스크롤, 1년 보기). 공휴일은 `constants/holidays.js`. `CautionSection`(설정 카드 안 위험 구역 아래 '복용 주의', 펼쳤을 때만 조회) |
| `components/chat/` | AI 채팅 UI: `ConversationList`(왼쪽 내 대화 목록, 답변 중·대기 중 표시, 연필 버튼으로 제목 바꾸기), `MessageBubble`(말풍선. 답은 blocks 순서대로 tool 묶음과 답 토막을 붙여서 보여 줌, blocks 없는 옛날 답만 문자 위치로), `AgentTrace`(단계별 생각·도구 타임라인), `SourceList`(근거 카드), `ChatComposer`(입력창·사진 첨부), `PhotoConfirm`(사진에서 찾은 약 이름 확인 카드), `ModelPicker`(머리말의 AI 모델 고르기. 대화를 열면 그 대화에서 마지막으로 답한 모델(답의 `extra.model`)로, 새 대화는 브라우저에 기억한 값으로). WebSocket 연결·이어받기는 `api/chat.js`(`askChat`·`resumeChat`) |
| `components/pharmacy/` | 약국/병원 찾기 UI (약국·병원 공통, 종류별 이름·색은 `pharmacyFormat.js`의 `KINDS`): `KakaoMap`(카카오맵, SDK·주소 찾기·둘레 시·군·구 찾기 `areasAround`는 `utils/kakaoMap.js`), `SimpleMap`(키가 없을 때 간이 지도), `PharmacyCard`(목록 한 줄, 펼치면 요일별 운영 시간), `pharmacyFormat.js` |
| `components/envelope/` | 약 봉투 분석 UI 도구: `dialog.jsx`(가운데 확인 창 `useDialog`), `drugFields.js`(수정 칸 검사 `validate`·단위 `UNITS`, 내 약 목록 값 `toMedication`·같은 약 비교 `sameKey`·복용방법 한 줄 `dosageText`·고친 값 덮어쓰기 `applyEdit`), `DrugEditor.jsx`('수정' 칸), `DrugName.jsx`(약 이름 칸: 확인됨·고른 이름·'혹시 이 약인가요?' 등). 채팅 사진 카드(`PhotoConfirm`)도 같이 씀. 약 봉투 화면(`pages/EnvelopeUpload`)은 분석 결과 한 칸: 줄마다 '수정'(`DrugEditor`), 조제일자 칸, '내 약 목록에 추가' |
| `utils/` | 화면과 무관한 도구 함수: `image.js`(채팅 사진은 원본을 보내고, 10MB 넘을 때만 브라우저에서 줄이기, 알약 사진은 고른 네모만 원본 해상도로 자르기 `cropImage`, 아이폰 HEIC를 고르면 JPG로 바꾸기 `toJpegIfHeic` — 사진 고르는 네 곳이 같이 씀) |
| `pages/` | 화면 하나당 파일 하나. 알약 사진으로 약 찾기는 `PillPhoto.jsx`(상태는 화면 안에만). 심평원 가져오기(`HiraImport.jsx`)는 독립 라우트가 없고 내 정보 안에서 섹션으로 쓰인다 |
| `styles/` | `index.css`(Tailwind import), `classes.js`(자주 쓰는 클래스 묶음) |

새 화면 추가 순서: `constants/endpoints.js` → `api/<기능>.js` + `api/index.js` → `pages/<화면>.jsx` → `router/index.jsx` → `constants/routes.js`(메뉴)
