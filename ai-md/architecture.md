# 구조

## Backend (`backend/app/`)

요청 흐름: **routers → services → (repositories · providers · rules)**

| 폴더 | 역할 | 의존해도 되는 것 |
|---|---|---|
| `routers/` | HTTP 경로. API 하나당 파일 하나. 요청 검증 후 서비스 호출만. 사진 업로드 검사는 `_image.py` 공통 | FastAPI, services, schemas, dependencies |
| `dependencies.py` | `USE_MOCK`에 따라 provider·repository 구현을 골라 라우터에 주입 | 전부 |
| `services/` | 기능 로직. **순수 함수**, 필요한 것은 인자로 받음 | schemas, rules, prompts, repositories·providers의 *인터페이스* |
| `repositories/` | DB 읽기·쓰기. Protocol + 메모리 구현 + SQL 구현 | db, schemas |
| `rules/` | 판정 (DUR 조합 경고, 섭취량 합산). dataclass 기반 순수 함수 | 표준 라이브러리만 |
| `providers/` | 외부 연동 (llm, embedding, ocr, public_data, drug_label — 채팅용 식약처 약 설명서 조회 `mfds.py`(e약은요 → 의약품 제품 허가정보), web_search — MCP 클라이언트 `mcp_client.py`, 네이버 지식백과 `naver.py`, 위키백과 `wikipedia.py`, 공통 글자 처리 `text.py`). `base.py` 인터페이스 + `mock.py` + 실제 구현 자리 | schemas, core/exceptions |
| `prompts/` | 채팅 모델별 프롬프트 묶음(`ChatPrompts`). `medgemma.py`(MedGemma 4B 실측으로 맞춘 문장). `CHAT_MODEL`로 고르고(`dependencies.prompts_dep`), 등록 안 된 모델이면 채팅이 오류(PROMPTS_NOT_FOUND)를 냄 — 다른 모델용 프롬프트를 그대로 쓰지 않도록 | 표준 라이브러리만 |
| `mcp_servers/` | 우리가 만든 MCP 서버. 지금은 `encyclopedia.py`(도구 `search_encyclopedia`·`suggest_drug_names`(오타 이름 제안), `WEB_SEARCH_PROVIDER`로 네이버·위키백과 선택). 백엔드가 요청마다 stdio로 띄움 | providers, core |
| `rag/` | 청크 분할, 인덱싱, 검색기 (mock / pgvector 자리) | providers, schemas |
| `schemas/` | Pydantic 요청·응답 모델. 성공 응답은 모두 `ApiResponse`(disclaimer 포함) 상속 | pydantic |
| `db/` | 엔진, SQLAlchemy 모델, pgvector 컬럼 | sqlalchemy |
| `core/` | 설정(.env), 표준 오류, 로깅. `exceptions.py`는 FastAPI 비의존 | - |

핵심 규칙:
- `services/`와 `rules/`는 **FastAPI와 DB(sqlalchemy)를 import하지 않는다** — 나중에 Rust로 옮기기 쉽게.
- 판정은 `rules/`가 하고, AI(LLM)는 판정 결과를 설명하는 문장만 만든다.
- 새 외부 연동은 `providers/<이름>/base.py` + `mock.py`를 먼저 만들고 `providers/factory.py`에 연결한다.
- 채팅 모델을 바꾸면 `prompts/<모델>.py`를 그 모델로 시험해 만들고 `prompts/__init__.py`의 `PROMPTS`에 등록한다. 안전 규칙(숫자·단정·복용량 검사 등)은 `rules/`에 있어 모델과 무관하게 그대로 적용된다.
- 새 저장소는 `repositories/<테이블>.py`에 Protocol + InMemory + Sql을 두고 `dependencies.py`에 연결한다.

새 API 추가 순서: `schemas/` → `rules/`(판정이 있으면) → `services/` → `routers/` → `main.py`의 `ROUTERS` → `tests/test_<이름>.py`

## Frontend (`frontend/src/`)

| 폴더 | 역할 |
|---|---|
| `api/` | 기능별 API 호출 함수. `client.js`가 fetch와 표준 오류(`ApiError`) 처리. 화면은 `../api`(index.js)에서 가져옴 |
| `constants/` | `endpoints.js`(API 경로), `routes.js`(화면 경로·메뉴), `drugs.js`(약 종류·시간대), `disclaimer.js` |
| `hooks/` | `useApi`, `useTypewriter`(채팅 답변 타자 효과) 등 공통 훅 |
| `router/` | 화면 라우팅 (`index.jsx`) |
| `layouts/` | `MainLayout` (헤더 메뉴 + 안내 배너 + 본문) |
| `components/common/` | 공통 UI: `DisclaimerBanner`, `Status`(Loading·ErrorMessage·PageTitle), `WarningBadge` |
| `components/drug/` | 약 관련 UI: `DrugCard` |
| `components/chat/` | AI 채팅 UI: `MessageBubble`(말풍선), `AgentTrace`(단계별 생각·도구 타임라인), `SourceList`(근거 카드), `ChatComposer`(입력창·사진 첨부), `PhotoConfirm`(사진에서 찾은 약 이름 확인 카드) |
| `utils/` | 화면과 무관한 도구 함수: `image.js`(사진을 보내기 전에 브라우저에서 줄이기) |
| `pages/` | 화면 하나당 파일 하나 |
| `styles/` | `index.css`(Tailwind import), `classes.js`(자주 쓰는 클래스 묶음) |

새 화면 추가 순서: `constants/endpoints.js` → `api/<기능>.js` + `api/index.js` → `pages/<화면>.jsx` → `router/index.jsx` → `constants/routes.js`(메뉴)
