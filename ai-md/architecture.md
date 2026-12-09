# 구조

## Backend (`backend/app/`)

요청 흐름: **routers → services → (repositories · providers · rules)**

| 폴더 | 역할 | 의존해도 되는 것 |
|---|---|---|
| `routers/` | HTTP 경로. API 하나당 파일 하나. 요청 검증 후 서비스 호출만 | FastAPI, services, schemas, dependencies |
| `dependencies.py` | `USE_MOCK`에 따라 provider·repository 구현을 골라 라우터에 주입 | 전부 |
| `services/` | 기능 로직. **순수 함수**, 필요한 것은 인자로 받음 | schemas, rules, repositories·providers의 *인터페이스* |
| `repositories/` | DB 읽기·쓰기. Protocol + 메모리 구현 + SQL 구현. `drugs.py`는 약 목록·상세 + e약은요 적재 저장 | db, schemas |
| `rules/` | 판정 (DUR 조합 경고, 섭취량 합산). dataclass 기반 순수 함수 | 표준 라이브러리만 |
| `providers/` | 외부 연동 (llm, embedding, ocr, public_data). `base.py` 인터페이스 + `mock.py` + 실제 구현 자리 | schemas, core/exceptions |
| `rag/` | 청크 분할, 인덱싱, 검색기 (mock / pgvector 자리) | providers, schemas |
| `schemas/` | Pydantic 요청·응답 모델. 성공 응답은 모두 `ApiResponse`(disclaimer 포함) 상속 | pydantic |
| `db/` | 엔진, SQLAlchemy 모델, pgvector 컬럼 | sqlalchemy |
| `core/` | 설정(.env), 표준 오류, 로깅. `exceptions.py`는 FastAPI 비의존. `Settings.is_mock(part)`로 부분별 mock 판단 | - |

`backend/scripts/` — 일회성 작업 스크립트. `ingest_e_drug.py`: e약은요 API(`providers/public_data/e_drug.py`) → `rag/indexer.py`(청킹·임베딩) → `repositories/drugs.py`(저장). `ingest_dur.py`: DUR 품목정보 API(`providers/public_data/dur.py`) → 같은 경로. `ingest_animal_csv.py`: 동물용 약 CSV(`providers/public_data/animal_csv.py`) → 저장 후 '허가정보' 항목만 임베딩. 항목(`drug_sections`)은 출처(`source`)별로 저장하고, 같은 출처끼리만 덮어쓴다.

검색 흐름(F06, 화면은 `/api/v1/search/stream`): 먼저 DB에서 제품명이 그대로 맞는 약을 찾아 있으면 그것만 보여 주고 끝. 없을 때만 공공 API(사람: e약은요·DUR 목록, 동물: 검역본부)를 동시에 부르고 먼저 응답한 API부터 저장 후 NDJSON 한 줄씩 보낸다(DB 검색 결과는 섞지 않음). DUR 상세·임베딩은 응답 뒤 BackgroundTasks. API에서 못 찾거나 문장 검색이면 의미 검색. 아래는 일반 `/api/v1/search` 흐름 — ① 제품명 일치(ILIKE 또는 pg_trgm `word_similarity` ≥ 0.5, 오타 허용) 결과를 먼저 ② 남은 자리는 질문 임베딩과 `drug_chunks.embedding <=> 질문벡터`(코사인 거리)로 채운다. 약 하나당 결과 하나. ③ 검색 대상(`kind`: 사람/동물)을 고른다. 검색어가 띄어쓰기 없는 짧은 단어면 `services/drug_loader.py`가 공공 API에서 실시간으로 그 이름을 찾아(사람: e약은요 → DUR 품목정보, 동물: 검역본부 허가 현황 odcloud `cond[품목명::LIKE]`) 새 약을 바로 저장하고(제품명 검색에 즉시 나옴), 청킹·임베딩은 FastAPI BackgroundTasks로 돌린다. 같은 (대상, 검색어)는 10분 동안 다시 부르지 않는다. 제품명이 그대로 들어간 약이 있으면 그 약들만 보여 준다. 임베딩 입력은 `"제품명 · 항목: 본문"`, 저장 본문은 청크 원문.

핵심 규칙:
- `services/`와 `rules/`는 **FastAPI와 DB(sqlalchemy)를 import하지 않는다** — 나중에 Rust로 옮기기 쉽게.
- 판정은 `rules/`가 하고, AI(LLM)는 판정 결과를 설명하는 문장만 만든다.
- 새 외부 연동은 `providers/<이름>/base.py` + `mock.py`를 먼저 만들고 `providers/factory.py`에 연결한다.
- 새 저장소는 `repositories/<테이블>.py`에 Protocol + InMemory + Sql을 두고 `dependencies.py`에 연결한다.

새 API 추가 순서: `schemas/` → `rules/`(판정이 있으면) → `services/` → `routers/` → `main.py`의 `ROUTERS` → `tests/test_<이름>.py`

## Frontend (`frontend/src/`)

| 폴더 | 역할 |
|---|---|
| `api/` | 기능별 API 호출 함수. `client.js`가 fetch와 표준 오류(`ApiError`) 처리. 화면은 `../api`(index.js)에서 가져옴 |
| `constants/` | `endpoints.js`(API 경로), `routes.js`(화면 경로·메뉴), `drugs.js`(약 종류·시간대), `disclaimer.js` |
| `hooks/` | `useApi` 등 공통 훅 |
| `router/` | 화면 라우팅 (`index.jsx`) |
| `layouts/` | `MainLayout` (헤더 메뉴 + 안내 배너 + 본문) |
| `components/common/` | 공통 UI: `DisclaimerBanner`, `Status`(Loading·ErrorMessage·PageTitle), `WarningBadge` |
| `components/drug/` | 약 관련 UI: `DrugCard` |
| `pages/` | 화면 하나당 파일 하나 |
| `styles/` | `index.css`(Tailwind import), `classes.js`(자주 쓰는 클래스 묶음) |

새 화면 추가 순서: `constants/endpoints.js` → `api/<기능>.js` + `api/index.js` → `pages/<화면>.jsx` → `router/index.jsx` → `constants/routes.js`(메뉴)
