# U-Fill

복약 정보 서비스의 **뼈대**입니다. 모든 기능은 mock 데이터를 돌려주고, AI·OCR·공공 API는 실제로 호출하지 않습니다.

> 이 서비스의 모든 정보는 의학적 조언이 아닌 일반 정보 제공 목적입니다.

## 기술 스택

| 영역 | 사용 기술 |
|---|---|
| Backend | Python 3.12.10, FastAPI, Pydantic v2, pydantic-settings |
| DB | PostgreSQL + pgvector, SQLAlchemy 2.x, psycopg 3, Alembic |
| Frontend | React (Vite, JavaScript), Tailwind CSS v4 (`@tailwindcss/vite`) |
| AI (예정) | llama.cpp `llama-server` — 채팅 MedGemma 4B, 임베딩 bge-m3 (포트 분리), OCR PaddleOCR |

## 실행 방법 (DB → backend → frontend)

### 1. DB (로컬 PostgreSQL + pgvector)

Docker는 쓰지 않습니다. 로컬에 PostgreSQL과 pgvector를 설치합니다. 아래는 macOS Homebrew 예시입니다.

```bash
brew install postgresql@17 pgvector
brew services start postgresql@17

# backend/.env의 POSTGRES_USER / POSTGRES_PASSWORD / POSTGRES_DB 값과 맞춘다
createuser -P medic
createdb -O medic medic_ai
```

> 마이그레이션이 `CREATE EXTENSION vector`를 실행합니다. 권한 오류가 나면 superuser로 한 번만 실행하세요:
> `psql -d medic_ai -c "CREATE EXTENSION IF NOT EXISTS vector;"`

DB가 꺼져 있어도 backend는 mock 모드로 동작합니다. 이때 `/health`의 `db`는 `"down"`입니다.

### 2. Backend

```bash
cd backend
cp .env.example .env          # 값 수정
python3.12 -m venv .venv      # 또는: uv venv --python 3.12.10 .venv
source .venv/bin/activate
pip install -r requirements.txt

alembic upgrade head          # 테이블 + vector 확장 생성 (DB 필요)
uvicorn app.main:app --reload # http://localhost:8000/docs
python -m pytest -q           # DB 없이 실행됨
```

### 3. Frontend

```bash
cd frontend
cp .env.example .env          # VITE_API_PROXY_TARGET=http://localhost:8000
npm install
npm run dev                   # http://localhost:5173
```

개발 서버가 `/api`, `/health` 요청을 백엔드로 프록시합니다.

## 환경 변수 (`backend/.env`)

| 변수 | 설명 |
|---|---|
| `POSTGRES_USER`, `POSTGRES_PASSWORD`, `POSTGRES_DB` | DB 계정 정보 |
| `DATABASE_URL` | `postgresql+psycopg://...` 접속 문자열 |
| `USE_MOCK` | `true`면 LLM·임베딩·OCR·공공데이터 모두 mock |
| `CHAT_BASE_URL`, `EMBED_BASE_URL` | llama-server 채팅 / 임베딩 주소 |
| `EMBEDDING_DIM` | 임베딩 차원 (`drug_chunks.embedding`) |
| `DATA_GO_KR_API_KEY` | 공공데이터포털 API 키 |
| `REQUEST_TIMEOUT_SECONDS` | 외부 호출 타임아웃 |
| `LOG_LEVEL` | 로그 수준 |
| `ENABLE_PLANT` | 식물용 약 정보 (확장, 기본 `false`) |

`.env`는 커밋하지 않습니다. 변수를 추가하면 `.env.example`에도 이름을 적어 주세요.

## 폴더 구조

자세한 계층 규칙은 [ai-md/architecture.md](ai-md/architecture.md)를 보세요.

```
backend/
  app/
    main.py              앱 생성, 라우터 등록, request_id 미들웨어
    dependencies.py      USE_MOCK에 따라 provider·repository 구현을 골라 주입
    routers/             API 하나당 파일 하나 + health.py
    services/            기능 로직 (순수 함수, FastAPI·DB 의존 없음)
    repositories/        DB 읽기·쓰기 (Protocol + 메모리 구현 + SQL 구현 자리)
    rules/               판정: interaction_rules.py, intake_limits.py
    providers/           외부 연동: llm/, embedding/, ocr/, public_data/ + factory.py
    rag/                 chunker.py, indexer.py, retriever.py
    schemas/             Pydantic 요청·응답 모델
    db/                  database.py, models.py, vector.py
    core/                config.py(.env), errors.py(표준 오류), exceptions.py, logging.py
  alembic/               마이그레이션 (0001_initial: 테이블 + vector 확장)
  tests/                 API마다 mock 응답 테스트
frontend/
  src/
    api/                 기능별 API 호출 함수 + client.js(표준 오류 처리) + index.js
    constants/           endpoints.js(API 경로), routes.js(화면 경로·메뉴), drugs.js, disclaimer.js
    hooks/               useApi.js
    router/              화면 라우팅
    layouts/             MainLayout (헤더 + 안내 문구)
    components/common/   DisclaimerBanner, Status, WarningBadge
    components/drug/     DrugCard
    pages/               Home, Search, DrugDetail, MyMeds, EnvelopeUpload, Interactions, Schedule
    styles/              index.css(Tailwind), classes.js
scripts/start_llm.sh     llama-server 2개 실행 자리 (주석 처리)
ai-md/                   AI용 프로젝트 문서 (CLAUDE.md가 불러옴)
docs/                    사람이 읽는 문서 (기획 등)
```

## 설계 규칙

1. 모든 API 요청·응답은 Pydantic 모델로 정의하고, 성공 응답에는 `disclaimer` 필드가 항상 들어갑니다.
2. 오류는 `{code, message, status, request_id, details}` 형식입니다. 응답 헤더 `X-Request-ID`와 같은 값입니다.
3. 판정(약 조합 경고, 섭취량 합산)은 `rules/`가 맡고, AI는 설명 문장만 만듭니다.
4. `services/`와 `rules/`는 FastAPI와 DB를 import하지 않습니다. 저장소·외부 연동은 함수 인자로 받습니다. DB 코드는 `repositories/`에만 둡니다.
5. 외부 연동은 `base.py`(인터페이스) + `mock.py`로 만들고 `USE_MOCK`으로 전환합니다. 실제 구현은 지금 `NOT_IMPLEMENTED`(501)를 돌려줍니다.

## 기능별 담당

| 번호 | 기능 | API | 화면 | 주요 파일 | 담당 |
|---|---|---|---|---|---|
| F01 | 개인 복약 정보 등록·조회 | `GET/POST /api/v1/my-meds` | 내 약 목록 | `services/my_meds.py`, `repositories/my_meds.py` | |
| F02 | 사람 약 정보 (e약은요) | `GET /api/v1/drugs/human[/{id}]` | 약 검색·상세 | `services/drugs.py` | |
| F03 | 동물용 약 정보 | `GET /api/v1/drugs/animal[/{id}]` | 약 검색 (탭) | `services/drugs.py` | |
| F04 | 건강기능식품 정보 | `GET /api/v1/supplements[/{id}]` | 약 검색 (탭) | `services/drugs.py` | |
| F05 | 약 봉투 사진 분석 | `POST /api/v1/ocr/envelope` | 약 봉투 사진 | `services/ocr.py`, `providers/ocr/` | |
| F06 | 통합 검색 (RAG, pgvector) | `GET /api/v1/search` | 약 검색 (통합 탭) | `services/search.py`, `rag/` | |
| F08 | 병용금기 경고 (DUR) | `POST /api/v1/interactions` | 조합 확인 | `rules/interaction_rules.py` | |
| F09 | 효능군 중복 경고 (DUR) | `POST /api/v1/interactions` (같은 응답) | 조합 확인 | `rules/interaction_rules.py` | |
| F10 | 약·음식 주의 정보 | `GET /api/v1/foods?drug_id=` | 약 상세 하단 | `services/foods.py` | |
| F11 | 하루 복용 일정 정리 | `POST /api/v1/schedule` | 하루 일정 | `services/schedule.py` | |
| F12 | 복용 상태 요약 | `GET /api/v1/summary` | 홈 상단 카드 | `services/summary.py` | |
| F07 | (비어 있음 — 채팅 예정) | - | - | - | |
| 확장 | 식물용 약 정보 | `GET /api/v1/drugs/plant` (501) | - | `routers/drugs_plant.py` | |

## DB 테이블

| 테이블 | 내용 |
|---|---|
| `drugs` | 약 기본 정보 (종류 human/animal/supplement/plant, 제품명, 업체명, 품목기준코드, 출처, 수정일) |
| `drug_sections` | 약 정보 항목 (효능/사용법/주의사항/상호작용/부작용/보관법) |
| `drug_chunks` | 검색용 청크 + `embedding vector(EMBEDDING_DIM)` |
| `my_meds` | 사용자 복약 목록 (시연용 가짜 프로필 `demo`) |
| `interaction_rules` | DUR 규칙 (병용금기 / 효능군중복) |
| `ocr_jobs` | 봉투 사진 분석 기록 (원본 사진은 저장하지 않음) |
