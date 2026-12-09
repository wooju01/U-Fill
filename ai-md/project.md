# 프로젝트 개요

**U-Fill** — 복약 정보 서비스. 사람 약·동물용 약·건강기능식품 정보를 찾아 보여주고, 복용 중인 약의 조합 경고와 하루 일정을 정리한다.
모든 화면과 응답에 "의학적 조언이 아닌 정보 제공" 안내를 넣는다.

## 현재 단계: 뼈대 (mock)

- 모든 기능은 mock 데이터를 돌려준다 (`USE_MOCK=true`).
- llama.cpp 라우터 서버는 띄울 수 있지만(`scripts/start_llm.sh`), 백엔드의 실제 호출 코드는 아직 없다. OCR(PaddleOCR), 공공데이터 API도 인터페이스와 mock만 있다.
- DB(PostgreSQL + pgvector) 테이블은 Alembic 마이그레이션으로 정의돼 있지만, 앱은 아직 DB를 쓰지 않는다 (저장소는 메모리 구현).

## 기술 스택

- Backend: Python 3.12 (`.python-version` + uv가 버전·패키지 관리, `uv sync` 한 번이면 준비 끝), FastAPI, Pydantic v2, pydantic-settings
- DB: PostgreSQL 18 + pgvector 0.8.7 (네이티브 우선, 없으면 `docker compose up -d`로 pgvector 이미지 사용. 팀 전체 18로 통일), SQLAlchemy 2.x, psycopg 3, Alembic
- Frontend: React (Vite, **JavaScript — TypeScript 안 씀**), Tailwind CSS v4 (`@tailwindcss/vite`, `tailwind.config.js` 없음)
- AI: llama.cpp `llama-server` 라우터 모드 (OpenAI 호환, 포트 하나, 모델 교체). 채팅 MedGemma 4B(`medgemma`), 임베딩 bge-m3(`bge-m3`) — `scripts/start_llm.sh`, `scripts/llm-models.ini`. OCR PaddleOCR

## 기능 목록

| 번호 | 기능 | API | 상태 |
|---|---|---|---|
| F01 | 개인 복약 정보 등록·조회 | `GET/POST /api/v1/my-meds` | mock |
| F02 | 사람 약 정보 (e약은요) | `GET /api/v1/drugs/human[/{id}]` | mock |
| F03 | 동물용 약 정보 | `GET /api/v1/drugs/animal[/{id}]` | mock |
| F04 | 건강기능식품 정보 | `GET /api/v1/supplements[/{id}]` | mock |
| F05 | 약 봉투 사진 분석 (OCR) | `POST /api/v1/ocr/envelope` | mock |
| F06 | 임베딩 기반 통합 검색 (RAG) | `GET /api/v1/search` | mock |
| F07 | AI 채팅 — 생각하고 도구를 부르는 에이전트 (ReAct, 최대 4단계, 키워드는 힌트로만. 도구: 우리 약 검색·식약처 약 설명서·백과사전·내 약·병용 확인·음식 주의, 우리 데이터에 없으면 식약처 약 설명서(e약은요 → 의약품 제품 허가정보, 부작용·상호작용 포함), 그래도 없으면 백과사전 MCP 서버(네이버 지식백과·위키백과)로 보충, 응급 표현·근거 없는 숫자 차단, 의사용 문장은 환자용으로, 약 이름만 물으면 효능·용법·부작용 등 항목별로 정리(AI는 칸만, 규칙이 근거 확인), "요약해 줘·간략하게"는 앞 답변을 규칙으로 줄임. 사진 첨부: OCR로 약 이름을 찾아 실제 약인지 확인 → 사용자가 고른 이름으로 질문, 여러 약이면 약마다 따로 찾고 자료 없는 약은 설명하지 않음) | `POST /api/v1/chat`, `POST /api/v1/chat/stream`(진행 상황 실시간, NDJSON), `POST /api/v1/chat/photo`(사진 → 약 이름, OCR은 mock) | mock / 실제 llama.cpp (`USE_MOCK_LLM=false`) / 실제 식약처·백과사전 (`USE_MOCK_WEB=false`, 식약처는 `DATA_GO_KR_API_KEY`, `WEB_SEARCH_PROVIDER=naver` + 네이버 키 또는 `wikipedia` + `WIKI_USER_AGENT`) |
| F08 | 병용금기 경고 (DUR) | `POST /api/v1/interactions` | mock |
| F09 | 효능군 중복 경고 (DUR) | `POST /api/v1/interactions` (같은 응답) | mock |
| F10 | 약·음식 주의 정보 | `GET /api/v1/foods?drug_id=` | mock |
| F11 | 하루 복용 일정 정리 | `POST /api/v1/schedule` | mock |
| F12 | 복용 상태 2~3줄 요약 | `GET /api/v1/summary` | mock |
| 확장 | 식물용 약 정보 | `GET /api/v1/drugs/plant` | 비활성 (501) |

## 실행

- Backend: `cd backend && uv run uvicorn app.main:app --reload` → http://localhost:8000/docs (최초 1회는 `uv sync`, DB 테이블은 `uv run alembic upgrade head`)
- Frontend: `cd frontend && npm run dev` → http://localhost:5173 (`/api`는 백엔드로 프록시)
- 테스트: `cd backend && python -m pytest -q` (DB 없이 동작)
- AI 채팅 답변 품질 확인: 백엔드·llama 서버를 켠 뒤 `python3 scripts/chat_eval.py` (질문은 `scripts/chat_eval_cases.json`, 보고서는 `eval-results/`, git 제외). 실측으로 고친 사례를 새로 찾으면 질문을 추가한다
