# 프로젝트 개요

**U-Fill** — 복약 정보 서비스. 사람 약·동물용 약·건강기능식품 정보를 찾아 보여주고, 복용 중인 약의 조합 경고와 하루 일정을 정리한다.
모든 화면과 응답에 "의학적 조언이 아닌 정보 제공" 안내를 넣는다.

## 현재 단계: 실제 동작 (부분별 mock 전환)

- 외부 연동은 기본으로 실제로 동작하고, 서버가 없는 부분만 `.env`에 `MOCK_<이름>=true`(LLM·EMBEDDING·DRUG_DB·WEB·OCR·PHARMACY·VISION)로 mock을 쓴다. 전체 전환 `USE_MOCK`은 없앰(2026-12-11). 아직 실제 연동이 없는 것은 건강기능식품(F04, 예시 데이터)·음식 주의(F10)·하루 일정(F11). 통합 검색 화면은 'AI 설명' 문장을 만들지 않음(2026-12-23, 느려서).
- 저장소(사용자·복약·세션폐기·OCR기록)는 PostgreSQL을 쓴다 (`USE_MOCK_DB=false`, `alembic upgrade head`).
- **예외: 약 검색(F02 사람 약, F03 동물용 약, F06 통합 검색)** 은 실제로 동작한다. 동물용 약은 검역본부 허가 현황 CSV 적재 + odcloud API 실시간 조회. 식약처 e약은요 API(일반의약품 위주 약 4,700건) + DUR 품목정보 API(전문의약품 포함 약 23,500건, 성분·약효 분류·DUR 주의) → `drugs`·`drug_sections` 저장 → 청킹 → bge-m3 임베딩 → `drug_chunks`(pgvector) 저장 → 코사인 검색. (`MOCK_EMBEDDING`·`MOCK_DRUG_DB`를 적지 않거나 false).
- AI 채팅(F07)은 llama.cpp 라우터(`scripts/start_llm.sh`)의 MedGemma로 실제 동작한다(`MOCK_LLM=false`, 보충 조회는 `MOCK_WEB=false`). 채팅의 '우리 약 검색'은 `MOCK_DRUG_DB=false`면 약 검색과 같은 pgvector DB를 쓰고, 채팅이 식약처에서 찾은 약은 응답 뒤에 이 DB에 저장·임베딩한다(다음 질문부터 우리 DB에서 찾음). 채팅 화면은 WebSocket으로 묻고, 대화는 계정별로 DB(`chat_conversations`·`chat_messages`)에 저장돼 다른 기기에서도 보이며, 답은 서버가 연결과 상관없이 끝까지 만든다(새로고침·다른 대화로 옮김 뒤 이어받기). 약 봉투 사진 분석(F05)은 8080 라우터의 Surya 2.5(`models.jsonc`의 surya 묶음, 처음 올릴 때 약 840MB를 받음)로 실제 동작한다(`MOCK_OCR=false`, `OCR_BASE_URL`은 비우면 라우터). 단독 서버(`scripts/ocr_bench/start_surya_server.sh`·`.bat`, 포트 8112)는 디버깅용으로만 남김. 채팅 사진 첨부도 같은 Surya 서버로 약 이름을 찾는다(`MOCK_OCR`). 그 밖의 공공데이터 API는 인터페이스와 mock만 있다. 통합 검색 화면에는 "AI 설명" 문장이 없음.
- 약 카탈로그는 약 검색 데이터(`drugs`)를 쓴다. 내 약 등록(F01)도 `MOCK_DRUG_DB=false`면 DB 약 번호로 등록한다(지훈님 mock 시드 0006은 비우고 0007에서 지움).

## 기술 스택

- Backend: Python 3.12 (`.python-version` + uv가 버전·패키지 관리, `uv sync` 한 번이면 준비 끝), FastAPI, Pydantic v2, pydantic-settings
- DB: PostgreSQL 18 + pgvector 0.8.7 (네이티브 우선, 없으면 `docker compose up -d`로 pgvector 이미지 사용. 팀 전체 18로 통일), SQLAlchemy 2.x, psycopg 3, Alembic
- Frontend: React (Vite, **JavaScript — TypeScript 안 씀**), Tailwind CSS v4 (`@tailwindcss/vite`, `tailwind.config.js` 없음)
- AI: llama.cpp `llama-server` 라우터 모드 (OpenAI 호환, 포트 하나, 모델 교체). 채팅 MedGemma 2 E4B(`medgemma2`, 기본 — 4B `medgemma`도 고를 수 있음), 임베딩 bge-m3(`bge-m3`), 약 봉투 OCR Surya 2.5(`surya`, API 이름 `datalab-to/surya-ocr-2.5`), 알약 사진 Qwen2.5-VL 3B(`qwen-vl`) — `scripts/start_llm.sh`, `scripts/llm-models.ini`(모두 `models.jsonc`에서 만듦). 채팅 사진 첨부도 같은 Surya. 사진 크기 조절은 Pillow

## 기능 목록

| 번호 | 기능 | API | 상태 |
|---|---|---|---|
| F01 | 개인 복약 정보 등록·조회 | `GET/POST /api/v1/medications`, `POST /api/v1/medications/import` (엑셀 11컬럼·편집 행 JSON 저장, 해시·정체성 중복 방지), `POST /api/v1/medications/import-pdf` (심평원 내 진료정보 열람 PDF: 같은 약의 처방 행·조제 행은 하나로 합침(처방기관+조제기관·출처 합침), 같은 날짜·상병 진료도 하나로 합침(병원 행 우선), 화면은 마법사) | 로그인 필수 (사용자별 분리) |
| F01 복용 주의 | 내 정보 왼쪽 '설정' 카드의 '위험 구역' 아래 칸(처음엔 접혀 있고 펼쳤을 때만 조회). 최근 30일 안에 하루라도 먹은 약에서 하루 최대 용량 초과·최대 투여기간 초과·마약류 구분·같은 성분, 이어서 병용금기·효능군 중복(같은 날 먹은 약끼리만)을 알림. AI 없이 규칙으로만 판정. 확인하지 못한 약과 기준이 없는 약은 이유와 함께 따로 보여 줌 | `GET /api/v1/medications/cautions`, `GET /api/v1/medications/cautions/combinations`(자료는 약을 등록할 때 받아 DB에 저장, 받는 중인 약은 `pending`) | 로그인 필수. 실제 (식약처 허가정보 `DATA_GO_KR_API_KEY` + DUR 품목정보·성분정보 `DUR_API_KEY`), `MOCK_DRUG_DB=true`면 예시 |
| F02 | 사람 약 정보 (e약은요). 상세 화면에 병용금기(DUR, 조회한 약만 DB 저장). 상세 화면·상세 정보 창에 '식약처에서 자세히 보기'(의약품안전나라 새 창, 품목기준코드가 있는 사람 약만) | `GET /api/v1/drugs/human[/{id}]`, `GET /api/v1/drugs/human/{id}/combo-taboos`, `POST /api/v1/drugs/human/ids`(약 이름 → 약 번호, 약 봉투 화면에서 이름을 누르면 상세 정보 창), `POST /api/v1/drugs/human/resolve`(약 이름 하나 → 약 번호, 우리 약 데이터에 없으면 공공 API에서 찾아 저장. 내 정보 화면에서 약 이름을 누르면 상세 정보 창) | 실제 (DB, 병용금기는 DUR API) |
| F03 | 동물용 약 정보 (검역본부 허가 현황 CSV) | `GET /api/v1/drugs/animal[/{id}]` | 실제 (DB) |
| F04 | 건강기능식품 정보 (약 검색 화면 탭은 뺌, API만 남음) | `GET /api/v1/supplements[/{id}]` | mock |
| F05 | 약 봉투 사진 분석 (OCR) — 약 이름과 복용방법(1회 양·하루 횟수·일수·식후 30분 같은 복용 시간)만 뽑음 — '1정씩3회7일분', 칸이 나뉜 '1정 | 3회 | 5일', 문장 '1회 1정, 1일 3회 식후 30분', '...'으로 잘려 인쇄된 이름(그 글자로 시작하는 약 3개까지 제안), 약제비 영수증의 숫자만 있는 '투약량 | 횟수 | 일수' 표(제목이 여러 줄로 나뉘거나 한 칸에 붙어 틀리게 읽혀도, 숫자 셋이 '1 6 3'처럼 한 칸에 띄어 읽혀도. 약 이름 → '(약 종류)' 줄 아래 성분 줄은 약 이름으로 보지 않음)를 읽고 표를 먼저 씀, 이름 앞뒤 특수 문자는 떼고, 읽은 이름이 약 데이터(`drugs`)에 똑같이 있으면 '확인됨'('캡술·캡셀·캅셀/캡슐', '그람/그램'은 같은 글자로 보고 맞으면 이름도 약 데이터 이름으로), 없으면 공공 API(의약품 제품 허가정보 → DUR → e약은요 순서, 앞에서 못 찾았을 때만 다음)에서 잘 읽은 부분으로 찾아 넣은 뒤(잘 읽은 부분이 들어간 약이 없으면 앞·뒤 한 글자 뺀 검색어로 한 번 더) 비슷한 이름을 '혹시 이 약인가요?'로 제안(사용자가 고름), 그래도 없으면 화면에 보여 주지 않고 '봉투에 있는 약이 빠졌으면 직접 추가해 주세요.'만 안내(허가가 취하·취소·만료된 약이면 그 사실과 날짜, 식약처가 제때 답하지 않으면 '식약처에서 확인하지 못했어요.'), 이름에 흐린 글자(OCR 확신 점수 0.6 미만)가 있으면 약마다 '읽을 수 없어요'로 가림, 복용방법 숫자도 흐리면 그 값만 '읽지 못했어요', 단위는 정·캡슐은 이름, 물약·가루약은 또렷한 봉투 글자 먼저(포·mL·매), 단위를 모르면 고른 제안 이름으로 채움, 읽은 글자 전체(개인정보 줄 뺌, 흐린 글자는 노란 배경)는 접어서 보여 줌, 사진을 고르면 바로 오른쪽에 그 사진(탭 메모리에만 두어 새로고침하면 사라짐, 누르면 화면 안의 창으로 크게). 분석 결과에서 바로(분석 결과 저장 기록 기능은 없앰): 줄마다 '수정'(복용방법은 모든 약, 이름은 '혹시 이 약인가요?' 제안도 확인됨도 없는 약만, 이름을 실제로 바꿨을 때만 '직접 고침', 고친 이름으로 사진 분석과 같은 기준(우리 약 데이터 → 공공 API)으로 다시 찾아 '확인됨'·'혹시 이 약인가요?'·'약 데이터에서 찾지 못했어요.'), 조제일자 칸(사진에서 읽으면(영수증 칸 먼저) 그 날짜, 못 읽으면 오늘, 직접 고르기), '내 약 목록에 추가'(약 데이터에서 확인된 약만, 제안을 고르지 않은 약은 알려 주고 뺌, 하루 횟수 없는 약은 먼저 고쳐야 함, 오늘 날짜면 날짜 확인, 같은 이름이 있으면 한 번 묻기, 하루 횟수 → 시간대, 1회 양·복용 시간은 메모) | `POST /api/v1/ocr/envelope`, `POST /api/v1/ocr/envelope/stream`(화면이 씀: 단계·읽은 줄 수 NDJSON, 글자 내용은 마지막 결과에만), `POST /api/v1/ocr/envelope/check-name`(직접 고친 이름 다시 찾기) | 실제 Surya 2.5 (`MOCK_OCR=false`, `OCR_BASE_URL`) |
| F06 | 통합 검색 (공공 API 실시간 조회, 사람/동물 선택. 화면은 스트리밍, 사람 약은 의약품 제품 허가정보 먼저, 없으면 e약은요·DUR) | `GET /api/v1/search/stream?kind=human\|animal` (NDJSON), `GET /api/v1/search` | 실제 (pgvector. 화면은 AI 설명 없음, 일반 `GET /search`의 `answer`만 채팅 모델이 만듦) |
| F07 | AI 채팅 — 생각하고 도구를 부르는 에이전트 (ReAct, 최대 4단계, 키워드는 힌트로만. 도구: 우리 약 검색·식약처 약 설명서·백과사전·내 약·병용 확인(실제 DUR 병용금기, 상세 화면과 같은 저장)·증상으로 약 찾기. 음식 데이터는 넣지 않기로 해서 술·음식 질문은 식약처 설명서의 상호작용·주의사항으로 답하고 설명서에 없는 음식은 없다고 알림, 동물용 약 답은 수의사 상담 안내, 우리 데이터에 없으면 식약처 약 설명서(의약품 제품 허가정보 → DUR → e약은요, 부작용·상호작용 포함), 그래도 없으면 백과사전 MCP 서버(네이버 지식백과·위키백과)로 보충, 근거 없는 숫자 차단(정식 방식은 그 문장만 빼고 안내, 응급 표현 감지는 2026-12-16에 뺐다가 2026-12-22부터 증상 지름길 앞에서 응급 문장 규칙으로 먼저 거름 — 걸리면 AI 질문 정리 없이 응급, 약 이름이 있어도), 약·건강과 관련 없는 질문(애니·저녁 메뉴 등)은 찾지 않고 AI가 자유롭게 잡담으로 답함(약 이름·규칙 힌트가 있을 때만 약 정보를 찾음), 의사용 문장은 환자용으로, 약 이름만 물으면 효능·용법·부작용 등 항목별로 정리(AI는 칸만, 규칙이 근거 확인), "요약해 줘·간략하게"는 앞 답변을 규칙으로 줄임(실험 모드는 AI 계획이 `rewrite_previous`를 골라 AI가 다시 씀. 실험 모드는 글로 친 여러 약 질문도 나누지 않고 한 흐름에서 AI가 약마다 찾고(최대 6단계), 오타일 때 비슷한 이름 후보를 AI에게 줌). 증상으로 약 찾기 도구('술 마시고 잠 깨는 약 뭐 있어?', '머리 아파'): 약 이름 없는 질문은 계획보다 먼저 C의 질문 정리를 돌려 증상·음식·응급이면 계획 없이 이 도구를 바로 부르고 응급이면 답 맨 앞에 119 안내, 앞 답의 약끼리 비교하는 질문('그중에 위에 부담이 덜한 건')은 계획으로 보내 설명서를 찾게 함, 이름을 말한 약을 묻는 질문('알레그라는 무슨 약이야', 우리 DB에 없는 이름 포함)도 종류 drug로 계획으로 보냄(2026-12-22 시험), 먼저 C 방식(2026-12-22 시험: AI가 질문을 종류·찾을 낱말·제형으로 정리 → 우리 약 데이터의 그 항목 조각 의미 검색(증상에 먹을 약은 일반의약품만) → 8080 `bge-reranker`로 거른 위 5개, 음식·응급·잡담이면 약을 찾지 않았다는 사실만), 못 찾으면 AI가 증상 낱말을 검색어로 적고 식약처 e약은요 효능 검색 → 규칙이 그 증상에 맞춘 약 5개를 고르고 AI 답 아래에 효능 원문 근거를 붙임(목록 밖 약 이름 문장은 뺌, 흐릿하면 되묻기, 어지러움은 상담 안내). 약 이름 없이 증상을 물었는데 자료가 없으면 MedGemma가 일반 건강 정보로 답함('AI 일반 정보' 표시, 숫자·약 이름 문장은 뺌). 사진 첨부: 약 봉투 분석(F05)을 그대로 불러 약 이름을 찾아(흐린 글자 가리기·제안 3개 포함, 못 찾으면 약 상자·처방전용 칸 규칙) 실제 약인지 확인 → 사용자가 고른 이름으로 질문, 여러 약이면 약마다 AI 계획으로 하나씩 찾고 바로 답하고(최대 3단계, 규칙 폴백) 자료 없는 약은 설명하지 않음. 대화 기록은 DB에 저장(채팅에 올린 사진은 보기용으로 줄인 것만 함께, 받자마자 '분석 중' 카드와 먼저 저장하고 끝나면 채움, 대화 삭제·동의 철회·탈퇴 때 삭제), 답은 서버 백그라운드에서 한 번에 하나씩 만들고 끊겨도 이어받음) | `WS /api/v1/chat/ws`(화면이 씀: 질문·이어받기, 첫 메시지로 토큰), `GET /api/v1/chat/models`(고를 수 있는 채팅 모델: 프롬프트가 등록된 모델, 질문마다 `ask.model`로 고름, 비우면 기본 채팅 모델(models.jsonc의 default_chat)), `GET /api/v1/chat/conversations[/{id}]`·`PATCH`·`DELETE /api/v1/chat/conversations/{id}`(내 대화 목록·내용·제목 바꾸기·지우기, 제목은 처음에 첫 질문), `POST /api/v1/chat`·`POST /api/v1/chat/stream`(대화를 저장하지 않는 HTTP 방식, NDJSON, `model`로 모델 고르기 — 질문 세트 `--model`이 씀), `POST /api/v1/chat/photo`(사진 → 약 이름, Surya OCR), `GET /api/v1/chat/photos/{말 번호}`(대화에 남긴 사진, 내 것만) | mock / 실제 llama.cpp (`MOCK_LLM=false`) / 실제 식약처·백과사전 (`MOCK_WEB=false`, 식약처는 `DATA_GO_KR_API_KEY`, `WEB_SEARCH_PROVIDER=naver` + 네이버 키 또는 `wikipedia` + `WIKI_USER_AGENT`) |
| F08 | 병용금기 경고 (DUR). 약은 우리 약 데이터(`drugs`), 판정은 상세 화면·채팅과 같은 DUR 병용금기 조회(저장한 약은 DB) | `POST /api/v1/interactions` | 실제 (DB + DUR, `DUR_API_KEY`). 확인 못 한 약은 `unchecked`. 같은 성분 중복(`same_ingredients`)도 함께. 약 검색 화면 오른쪽 '조합확인' 목록(지금 먹는 약 `GET /api/v1/medications/current` + 검색에서 담은 약)도 이 API를 `explain=false`(AI 설명 없이)로 씀 |
| F09 | 효능군 중복 경고 (DUR `getEfcyDplctInfoList03`의 효능군, 서버 메모리에 하루 기억. 약효 분류는 쓰지 않음) | `POST /api/v1/interactions` (같은 응답) | 실제 (DB + DUR) |
| F10 | 약·음식 주의 정보 | `GET /api/v1/foods?drug_id=` | mock (음식 데이터는 넣지 않기로 함, 채팅 도구에서도 뺌) |
| F11 | 하루 복용 일정 정리 | `POST /api/v1/schedule` | mock |
| F12 | 복용 상태 2~3줄 요약. 조합 경고는 F08·F09와 같은 판정, **오늘 먹는 약**(조제일부터 복용일수 동안, 조제일자 없는 직접 등록은 늘)끼리만 | `GET /api/v1/summary` | 로그인 필수 (사용자별 분리) |
| F13 | 약국/병원 찾기 — 내 위치(브라우저 위치 권한) 또는 찾은 주소 주변 약국·병원을 지도·목록으로. 약국·병원 체크박스로 하나만 또는 둘 다 봄(고른 종류만 불러옴). 거리 범위·지금 영업 중만 보기, 누르면 요일별 운영 시간(병원은 진료과목도)·전화·길찾기. 자료는 **약국·병원 MCP 서버**(`list_pharmacies_in_area`·`list_hospitals_in_area` — 위치 둘레의 시·군·구 전체(문 닫은 곳 포함), `search_nearby_*` — 지역을 모를 때만, 지금 문 연 곳만, `get_pharmacy_detail`·`get_hospital_detail`)로만 가져옴. 시·군·구는 화면이 카카오로 찾음(가운데 + 반경 8방향). 지도는 카카오맵(`frontend/.env`의 `VITE_KAKAO_MAP_KEY`, JavaScript 키), 키가 없거나 못 불러오면 방향·거리만 보여 주는 간이 지도 + 정해진 위치 버튼 | `POST /api/v1/pharmacies/nearby` (위치가 접속 로그에 남지 않게 POST), `GET /api/v1/pharmacies/{id}`, 병원은 `POST /api/v1/hospitals/nearby`·`GET /api/v1/hospitals/{id}`(모양 같음) | 실제 (국립중앙의료원, `PHARMACY_API_KEY`, 비우면 `DATA_GO_KR_API_KEY`. 병원은 15000736 활용신청이 따로 필요, `HOSPITAL_API_KEY`를 비우면 약국 키). 키가 없거나 활용신청 전인 쪽만 예시(`is_sample`) |
| 알약 | 알약 사진으로 약 찾기 — 앞면(필수)·뒷면(선택) 사진(사진 위를 끌어 알약 한 알을 네모로 고르면 그 부분만 원본 해상도로 잘라 보냄)을 Qwen2.5-VL 3B가 읽어 각인·모양·색·분할선·제형만 JSON으로 뽑고(약 이름은 묻지 않음), 우리 DB의 식약처 낱알식별 정보와 견줘 일치도(각인 60·모양 15·색 15·분할선 5·제형 5) 순으로 후보 5개 + 약사 확인 안내. 캡슐끼리는 경질·연질, 타원형·장방형을 가리지 않음(AI가 자주 틀림). 각인을 읽었으면 각인(pg_trgm)으로 찾고 모양·색은 점수에만, 각인이 없으면 모양·색으로 거름. 낱알식별 API는 각인·모양·색으로 거르지 못해 전체를 DB에 받아 둠(`scripts/ingest_pill_id.py`, 약 2만 5천 건 1~2분), 가장 잘 맞는 약이 60점 미만이고 마지막으로 받은 지 7일이 지났으면 뒤에서 전체를 다시 받음. 화면은 메뉴 '알약 사진' | `POST /api/v1/pills/identify` | 실제 Qwen2.5-VL (`MOCK_VISION`, 8080 라우터 `qwen-vl`) + 식약처 낱알식별 정보(`PILL_ID_API_KEY`, 0018 `pill_identities`), `MOCK_DRUG_DB=true`면 예시 알약 |
| 확장 | 식물용 약 정보 | `GET /api/v1/drugs/plant` | 비활성 (501) |
| 동의 | 민감정보(건강정보) 저장 동의서 하나(`health_info`): 심평원 PDF 가져오기·약 봉투 사진. 전문·버전은 DB(`consent_forms`, 버전별 행)에 두고 새 버전은 행을 추가한다. 화면은 `GET`으로 받아 보고 `POST`로 동의하며 동의 여부는 `privacy_consents`에 기록. `DELETE /api/v1/consents/{key}`로 철회하면 동의 기록과 저장된 진료·투약 정보(내 약·진찰 기록), 채팅에 올린 사진을 함께 지운다 (복구 불가). 내 정보 화면 왼쪽 '⚙ 설정'을 펼치면 '한쪽에 볼 카드 수'와 따로 접었다 펼 수 있는 '위험 구역' (동의 철회하기·회원탈퇴, 두 번 묻고 경고) | `GET/POST/DELETE /api/v1/consents/{key}` | 로그인 필수 (사용자별) |
| 인증 | 회원가입·로그인·내 정보·로그아웃·회원탈퇴 (`DELETE /api/v1/auth/me`가 계정과 저장된 모든 사용자 정보를 함께 지움, 복구 불가) | `POST /api/v1/auth/signup`·`POST /api/v1/auth/login`, `GET /api/v1/auth/me`·`POST /api/v1/auth/logout`·`DELETE /api/v1/auth/me` | 메모리 저장 (JWT, 세션별 폐기) |

## 실행

- Backend: `cd backend && uv run uvicorn app.main:app --reload` → http://localhost:8000/docs (최초 1회는 `uv sync`, DB 테이블은 `uv run alembic upgrade head`)
- Frontend: `cd frontend && npm run dev` → http://localhost:5173 (`/api`는 백엔드로 프록시)
- 테스트: `cd backend && python -m pytest -q` (DB 없이 동작)
- AI 채팅 답변 품질 확인: 백엔드·llama 서버를 켠 뒤 `python3 scripts/chat_eval.py`(채팅은 로그인 필요: 실행할 때 아이디·비밀번호를 묻고, `CHAT_EVAL_LOGIN_ID`·`CHAT_EVAL_PASSWORD` 환경 변수로도 줄 수 있음. 몇 개만은 `--only <id>`, 다른 채팅 모델로는 `--model <모델>`) (질문은 `scripts/chat_eval_cases.json`, 실험 모드용 새 지문은 `--cases scripts/chat_eval_cases_v2.json`(28개, 분류별 점수), 보고서는 `eval-results/`, git 제외). 실측으로 고친 사례를 새로 찾으면 질문을 추가한다
- 의미 검색(임베딩) 코사인 점수·정확도·속도: `cd backend && PYTHONPATH=. uv run python ../scripts/embed_eval.py [--no-rerank] [--sections efficacy] [--label 이름]` (질문 117개 `scripts/embed_eval_cases.json`, 지훈님 질문지 모양: 분명한 42·애매한 8·묶음 6·연속 6·응급 8·음식·생활 7·건강 잡담 10·엉뚱한 30, 분류별 점수와 '이 점수 밑이면 버린다' 기준선 표. reranker는 8080 라우터의 `bge-reranker`(models.jsonc, 처음 부를 때 606MB를 받음), 보고서는 `eval-results/embed-*.md`). 찾은 약을 MedGemma 2에 넘겨 답 비교: `PYTHONPATH=. uv run python ../scripts/rag_eval.py [--top 5] [--only 아이디]`(rag: true인 30개, A 임베딩 위 5개 / B reranker 위 5개·거의 0점이면 자료 없이, `eval-results/rag-*.md`). 실제 통합 검색의 의미 검색 점수는 백엔드 로그 '의미 검색 점수'(검색어는 남기지 않음)

### 임베딩 서버 (bge-m3, llama.cpp `llama-server`)

모델: `gpustack/bge-m3-GGUF:Q8_0` (약 635MB, 1024차원, 한국어 포함 다국어). 저장소 밖에 둔다.

- 기본(팀 공통): `python3 scripts/ensure_models.py`로 `models.jsonc`에서 `scripts/llm-models.ini`를 만들고 llama 서버를 켜 모델을 확인·받아 둔다. 그 뒤 `./scripts/start_llm.sh` — 라우터 모드, 포트 8080. 요청의 `model` 값이면 그 모델을 올린다.
- 자동 실행(macOS·Linux): `MOCK_LLM=false`면 백엔드가 켜질 때 꺼져 있는 llama 서버를 띄우고, 모든 모델에 `ensure`를 돌린다(VRAM 맞춤 999→32→16→8→4→0, 결과는 `models.local.jsonc`, 이미 조절된 모델은 건너뜀, 999 성공도 남김). 이미 준비됐으면(READY 일치 + 마지막 기본 채팅 모델 상주) 조절·올리기를 통째로 건너뛴다. 그 뒤 `models.jsonc` 순서(임베딩 → 같이 쓰는 모델 → 기본 채팅 모델)대로 미리 올린다 — 처음이면 이때 Hugging Face에서 받는다(로그 `.llm/llama-server.log`, 백엔드를 꺼도 llama 서버는 그대로). 확인·끄기·미리 올리기: `cd backend && uv run python -m app.core.llm_server status|stop|preload`
- 임베딩만 따로 띄우기 (Windows 등 `start_llm.sh`를 못 쓸 때): [llama.cpp 릴리스](https://github.com/ggml-org/llama.cpp/releases)의 `llama-*-bin-win-cpu-x64.zip`을 풀고
  `llama-server.exe -m <경로>\bge-m3-Q8_0.gguf --embedding --pooling cls -c 8192 -b 8192 -ub 8192 --host 127.0.0.1 --port 8081`
  → `backend/.env`의 `LLM_BASE_URL=http://127.0.0.1:8081/v1` (단독 서버는 `model` 값을 무시한다)
- 확인: `curl http://127.0.0.1:<포트>/health` → `{"status":"ok"}`

### e약은요 데이터 적재 (청킹 + 임베딩 + 저장)

1. `backend/.env`에 `DATA_GO_KR_API_KEY`, `E_DRUG_API_URL`, `MOCK_EMBEDDING=false`, `MOCK_DRUG_DB=false`
2. `cd backend && uv run alembic upgrade head`
3. `uv run python -m scripts.ingest_e_drug` (전체 약 4,700건. CPU에서 수 시간 걸림, 멈춰도 다시 실행하면 이어서 진행)
   - 일부만: `--pages 2` (200건), 제품명으로: `--name 타이레놀`, 다시 임베딩: `--force`
4. DUR 품목정보: `.env`에 `DUR_API_URL`, `DUR_API_KEY` 후 `uv run python -m scripts.ingest_dur` (약 23,500건, 먼저 유형별 상세를 몇 분간 받은 뒤 적재. 이어하기 가능)
   - 같은 품목기준코드면 한 약으로 합친다. e약은요가 기본 정보, DUR은 e약은요가 있는 약에는 '주의사항'(임부금기·노인주의 등)만 보탠다. e약은요가 없는 약은 DUR의 효능(약효 분류·성분)·주의사항·보관법을 쓴다.
   - 병용금기(약 79만 건)는 적재하지 않는다. 사람 약 상세 화면에서 그 약의 품목기준코드로 DUR `getUsjntTabooInfoList03`를 실시간 조회하고 상대 성분별로 묶어 보여 준다(최대 1,000건). 조회한 약만 `drug_combo_taboos`(상대 성분별 한 줄)·`drug_combo_taboo_fetches`(조회 시각·건수, 0건도 기록)에 저장하고 다음부터는 DB에서 읽는다(30일 지나면 다시 조회, 0008). 조합 경고(F08)·복용 요약(F12)·채팅 병용 확인도 같은 조회를 쓴다.
5. 동물용 약: 공공데이터포털 '농림축산검역본부 동물용의약품등 품목 등록현황' CSV(cp949)를 받아 `backend/data/animal/`에 두고(저장소에 올리지 않음)
   `uv run python -m scripts.ingest_animal_csv data/animal/<파일>.csv` (약 8,200건 저장은 몇 초, 임베딩은 1시간 안팎. 이어하기 가능, `--no-embed`면 저장만)
   - 동물용의약품·의약외품만 넣고 의료기기는 뺀다. CSV에 적응증이 없어 효능 문장 없이 '허가정보'(구분·성분·업종·허가번호·허가일·업체) 항목 하나만 둔다.
   - 예전 허가결과 파일(2019)은 2023 파일을 넣은 뒤 `--unlisted`로 넣는다. 2019 파일에만 있는 약(약 630건)은 '2023 허가 목록에 없음'(허가 취소 가능)으로 저장되고, 2023 파일을 넣을 때 이미 있던 약은 '있음'으로 고친다.
   - 통합 검색의 동물용 약 실시간 조회: `.env`에 `ANIMAL_API_URL=https://api.odcloud.kr/api`, `ANIMAL_API_KEY`(공공데이터포털 3037261 활용신청 키). 기본 자료는 2019-09-30이라, DB(2023 CSV)에 없던 약은 `drugs.permit_status`='2023 허가 목록에 없음'(허가 취소 가능성, 실제 취소 여부는 모름)으로 저장하고 화면에 경고로 보여준다. CSV 약은 '2023 허가 목록에 있음'. 최신 자료 15112723을 활용신청하면 `ANIMAL_API_PATH=15112723/v1/uddi:1747c22b-7e47-4f72-a5c3-978100066f96`로 바꾼다(새 약은 '있음').
