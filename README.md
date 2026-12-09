# U-Fill

복약 정보 서비스의 **뼈대**입니다. 모든 기능은 mock 데이터를 돌려주고, AI·OCR·공공 API는 실제로 호출하지 않습니다.

> 이 서비스의 모든 정보는 의학적 조언이 아닌 일반 정보 제공 목적입니다.

## 기술 스택

| 영역 | 사용 기술 |
|---|---|
| Backend | Python 3.12 (uv가 버전·패키지 관리), FastAPI, Pydantic v2, pydantic-settings |
| DB | PostgreSQL + pgvector, SQLAlchemy 2.x, psycopg 3, Alembic |
| Frontend | React (Vite, JavaScript), Tailwind CSS v4 (`@tailwindcss/vite`) |
| AI | llama.cpp `llama-server` 라우터 모드(포트 하나, 모델 교체) — 채팅 MedGemma 4B, 임베딩 bge-m3 / OCR PaddleOCR(예정) |

## 실행 방법 (DB → backend → frontend)

### 0. 준비물과 처음 1회 순서

준비물: Git, [uv](https://docs.astral.sh/uv/)(Python 3.12 자동 설치), Node.js 20 이상 (`node --version`으로 확인), B안일 때만 Docker.

```bash
git clone <저장소 주소> U-Fill && cd U-Fill
```

처음 1회만 순서대로 하면 된다: ① DB 준비(1절) → ② backend `.env` + `uv sync` + 마이그레이션(2절) → ③ frontend `.env` + `npm install`(3절).
둘째 날부터는 [매일 켤 때](#매일-켤-때요약)만 보면 된다.

### 1. DB (PostgreSQL 18 + pgvector)

이 PC에 PostgreSQL이 있으면 **그걸 먼저 씁니다 (A안)**. 없을 때만 Docker로 띄웁니다 (B안). 팀 전체가 18(최신 안정 버전)로 맞춥니다.
자동으로 준비하려면 (A안·B안 자동 선택, 비밀번호는 로그에 남지 않음):

```bash
python3 scripts/setup_db.py            # DB 확인 후 없으면 Docker로 띄움
python3 scripts/setup_db.py --check    # 상태만 확인
python3 scripts/setup_db.py --dry-run  # 실행 없이 할 일만 출력
```

#### A안. 네이티브 PostgreSQL 사용

##### macOS (Homebrew)

```bash
brew install postgresql@18 pgvector
brew services start postgresql@18

# postgresql@18은 keg-only라 psql이 PATH에 안 잡힌다. 한 번만 등록:
echo 'export PATH="$(brew --prefix)/opt/postgresql@18/bin:$PATH"' >> ~/.zshrc
source ~/.zshrc
psql --version   # 버전이 나오면 OK

# backend/.env의 POSTGRES_USER / POSTGRES_PASSWORD / POSTGRES_DB 값과 맞춘다
createuser -P ufill
createdb -O ufill ufill
```

##### Windows

1. [PostgreSQL 다운로드 페이지](https://www.postgresql.org/download/windows/)에서 EDB 설치 파일(**PostgreSQL 18**)을 받아 실행합니다. 설치 중 정한 `postgres` 슈퍼유저 비밀번호를 기억해 둡니다. (포트 `5432` 기본값 유지)
2. pgvector를 설치합니다. → 아래 **pgvector 설치 › Windows (빌드해서 설치)** 참고
3. SQL Shell(`psql`) 또는 pgAdmin으로 접속해 DB와 유저를 만듭니다. 아래는 SQL Shell 예시입니다. (`backend/.env`의 `POSTGRES_USER` / `POSTGRES_PASSWORD` / `POSTGRES_DB` 값과 맞춘다)

```sql
CREATE USER ufill WITH PASSWORD 'change_me';
CREATE DATABASE ufill OWNER ufill;
```

4. `psql` 실행 파일 경로(`C:\Program Files\PostgreSQL\18\bin`)를 PATH에 추가하면 터미널에서 `psql`, `createdb` 명령을 바로 쓸 수 있습니다.

> 마이그레이션이 `CREATE EXTENSION vector`를 실행합니다. 권한 오류가 나면 superuser(`postgres`)로 한 번만 실행하세요:
> `psql -d ufill -c "CREATE EXTENSION IF NOT EXISTS vector;"`

#### B안. Docker로 띄우기 (A안이 안 될 때만)

루트의 `docker-compose.yml`이 pgvector가 들어있는 `pgvector/pgvector:pg18` 이미지를 쓴다. pgvector 별도 설치가 필요 없다.

```bash
docker compose up -d                     # B안으로 띄우기
docker exec ufill-db pg_isready -U ufill # "accepting connections"이면 정상
docker compose down                      # 내리기 (데이터는 ufill-pgdata 볼륨에 유지)
```

> Windows PowerShell은 줄 끝의 `\` 대신 `` ` `` (백틱)을 씁니다.
>
> **`port is already allocated` / `address already in use` 오류**: 네이티브 PostgreSQL이 5432를 쓰는 경우입니다.
> 이 경우 B안을 쓰지 말고 네이티브를 그대로 쓰세요. 그래도 Docker로 띄워야 하면 앞쪽 포트만 바꿔 다시 띄운 뒤,
> `.env`의 `DATABASE_URL` 포트도 같은 번호(`…@localhost:5434/ufill`)로 적으세요. 다른 설정은 그대로입니다.
>
> ```bash
> docker compose down
> POSTGRES_PORT=5434 docker compose up -d
> ```
>
> B안은 pgvector가 이미지에 들어있어 아래 **pgvector 설치** 절을 건너뜁니다.

DB가 꺼져 있어도 backend는 mock 모드로 동작합니다. 이때 `/health`의 `db`는 `"down"`입니다.

### pgvector 설치 (A안만)

PostgreSQL만 깔아서는 안 되고, pgvector 패키지를 따로 깔아야 `CREATE EXTENSION vector`가 동작합니다. B안(Docker)은 이미지에 들어있어 건너뜁니다.

#### macOS (Homebrew)

```bash
brew install pgvector   # postgresql@18용 빌드가 함께 깔립니다
psql -d ufill -c "CREATE EXTENSION IF NOT EXISTS vector;"
```

#### Windows (빌드해서 설치)

pgvector는 Windows용 설치 파일(zip·dll)을 제공하지 않습니다. 공식 방법은 Visual Studio C++ 도구로 직접 빌드하는 것입니다.

1. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)를 설치하면서 **"C++를 사용한 데스크톱 개발"**을 체크합니다. (Git도 필요합니다)
2. 시작 메뉴에서 **`x64 Native Tools Command Prompt for VS`**를 **관리자 권한으로** 실행합니다. (일반 cmd·PowerShell에는 `nmake`가 없습니다)
3. 아래 명령을 실행합니다.

```bat
set "PGROOT=C:\Program Files\PostgreSQL\18"
cd %TEMP%
git clone --branch v0.8.7 https://github.com/pgvector/pgvector.git
cd pgvector
nmake /F Makefile.win
nmake /F Makefile.win install
```

4. SQL Shell 또는 pgAdmin에서 확인합니다.

```sql
CREATE EXTENSION IF NOT EXISTS vector;
```

> 문제가 생기면 [pgvector 공식 문서의 Windows 설치 노트](https://github.com/pgvector/pgvector#installation-notes---windows)를 보세요.

#### 설치 확인 (공통)

```bash
# 패키지가 깔려 있는지 (한 줄이라도 나오면 OK)
psql -d ufill -c "SELECT * FROM pg_available_extensions WHERE name = 'vector';"
# DB에 활성화됐는지 (alembic upgrade head가 자동으로 해 줍니다)
psql -d ufill -c "SELECT * FROM pg_extension WHERE extname = 'vector';"
```

> `extension "vector" is not available` 오류가 나면 패키지 설치가 안 된 것입니다. 위 OS별 설치를 먼저 하세요.

### 2. Backend (FastAPI)

```bash
cd backend
cp .env.example .env    # 최초 1회. POSTGRES_*와 DATABASE_URL이 1절에서 만든 DB와 일치해야 한다
uv sync                 # 최초 1회 (Python 3.12·패키지 자동 준비, activate·pip 불필요)

uv run alembic upgrade head           # 최초 1회 + 마이그레이션 추가될 때마다 (테이블 + vector 확장 생성)
uv run uvicorn app.main:app --reload  # http://localhost:8000, 터미널을 차지하므로 켜 둔다
uv run python -m pytest -q            # 테스트 (DB 없이 실행됨, 다른 터미널에서)
# AI 채팅 답변 품질 질문 세트 (백엔드·llama 서버를 켠 뒤, 저장소 루트에서) → eval-results/chat-<날짜>.md
# python3 scripts/chat_eval.py [--only overview-rx typo] [--list]
```

확인: http://localhost:8000/docs (API 문서), http://localhost:8000/health (`db`가 `"up"`이면 DB 연결 정상).
DB가 꺼져 있어도 backend는 mock 모드로 동작한다. 이때 `/health`의 `db`는 `"down"`이다.

### 3. Frontend (React + Vite)

```bash
cd frontend
cp .env.example .env  # 최초 1회 (VITE_API_PROXY_TARGET=http://localhost:8000, 백엔드 주소)
npm install           # 최초 1회
npm run dev            # http://localhost:5173, 터미널을 차지하므로 켜 둔다
```

개발 서버가 `/api`, `/health` 요청을 백엔드(8000번)로 프록시하므로 CORS 설정 없이 그대로 호출한다.
백엔드를 먼저 켜야 화면에 데이터가 나온다. 배포용 빌드가 필요하면 `npm run build` (결과물은 `dist/`).

### 4. LLM 서버 (llama.cpp, 선택)

지금 백엔드는 `USE_MOCK=true`라 LLM 서버 없이도 동작한다. 실제 AI를 붙여 볼 때만 켠다.

```bash
brew install llama.cpp      # 최초 1회 (macOS)
./scripts/start_llm.sh      # http://127.0.0.1:8080, 터미널을 차지하므로 켜 둔다
```

Windows (PowerShell):

```powershell
winget install llama.cpp    # 최초 1회, 설치 후 터미널을 다시 연다
.\scripts\start_llm.ps1      # http://127.0.0.1:8080
```

- 임베딩(bge-m3) 서버를 **따로 띄우지 않는다** (예: 8081 단독 서버 X). 약 검색 적재·검색도 같은 8080에 `"model": "bge-m3"`로 요청한다.

- 라우터 모드로 **포트 하나(8080)** 만 쓴다. 요청의 `"model"` 값(`medgemma` = 채팅, `bge-m3` = 임베딩)에 따라 필요한 모델을 올린다.
- 기본은 한 번에 모델 하나만 올리고 교체한다. 교체마다 수 초가 걸리며, 메모리가 넉넉하면 `LLM_MODELS_MAX=2 ./scripts/start_llm.sh`로 둘 다 올려 둔다.
- 모델 목록·옵션은 `scripts/llm-models.ini`. 처음 요청할 때 Hugging Face에서 모델을 받는다(MedGemma 약 2.5GB + 이미지용 약 0.8GB, bge-m3 약 0.6GB).
- 확인: `curl localhost:8080/models` (모델 목록과 `loaded`/`unloaded` 상태)

### 매일 켤 때(요약)

```bash
python3 scripts/setup_db.py --check                  # DB 살아있는지 (응답 없으면 1절 참고)
cd backend && uv run uvicorn app.main:app --reload   # 터미널 1
cd frontend && npm run dev                            # 터미널 2
```

→ http://localhost:5173 접속. API 문서는 http://localhost:8000/docs.

## 환경 변수 (`backend/.env`)

| 변수 | 설명 |
|---|---|
| `POSTGRES_USER`, `POSTGRES_PASSWORD`, `POSTGRES_DB` | DB 계정 정보 |
| `DATABASE_URL` | `postgresql+psycopg://...` 접속 문자열 |
| `USE_MOCK` | `true`면 LLM·임베딩·OCR·공공데이터 모두 mock |
| `LLM_BASE_URL` | llama-server 라우터 주소 (포트 하나, `scripts/start_llm.sh`) |
| `CHAT_MODEL`, `EMBED_MODEL` | 라우터에 보낼 모델 이름 (`scripts/llm-models.ini`의 섹션 이름) |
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
scripts/start_llm.sh     llama-server 라우터 실행 (포트 하나, 모델 교체)
scripts/llm-models.ini   라우터 모델 프리셋 (medgemma, bge-m3)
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
| F07 | AI 채팅 (생각하고 도구를 부르는 에이전트) | `POST /api/v1/chat`, `POST /api/v1/chat/stream`, `POST /api/v1/chat/photo` | AI 채팅 | `services/chat.py`, `services/chat_tools.py`, `services/chat_photo.py`, `rules/chat_guard.py`, `providers/llm/llamacpp.py`, `providers/drug_label/mfds.py`, `mcp_servers/encyclopedia.py`, `providers/web_search/mcp_client.py` | 김우주 |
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
