# U-Fill

복약 정보 서비스의 **뼈대**입니다. 대부분 기능은 mock 데이터를 돌려줍니다. **약 검색(사람 약·동물용 약·통합 검색)만 실제 공공 API와 DB로 동작**합니다 → [5. 약 검색 데이터](#5-약-검색-데이터-실제-연동).

> 이 서비스의 모든 정보는 의학적 조언이 아닌 일반 정보 제공 목적입니다.

## 기술 스택

| 영역 | 사용 기술 |
|---|---|
| Backend | Python 3.12 (uv가 버전·패키지 관리), FastAPI, Pydantic v2, pydantic-settings |
| DB | PostgreSQL + pgvector, SQLAlchemy 2.x, psycopg 3, Alembic |
| Frontend | React (Vite, JavaScript), Tailwind CSS v4 (`@tailwindcss/vite`) |
| AI | llama.cpp `llama-server` 라우터 모드(포트 하나, 모델 교체) — 채팅 MedGemma 4B, 임베딩 bge-m3 / 약 봉투 OCR Surya 2.5(llama.cpp 서버 따로, 포트 8112), 채팅 사진 첨부도 같은 Surya |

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
# python3 scripts/chat_eval.py [--only overview-rx typo] [--list] [--model medgemma2]
# 채팅은 로그인이 필요해서 실행할 때 아이디·비밀번호를 묻는다 (CHAT_EVAL_LOGIN_ID·CHAT_EVAL_PASSWORD 환경 변수로도 가능)
```

확인: http://localhost:8000/docs (API 문서), http://localhost:8000/health (`db`가 `"up"`이면 DB 연결 정상).
DB가 꺼져 있어도 backend는 mock 모드로 동작한다. 이때 `/health`의 `db`는 `"down"`이다.

### 2-R. Backend (Rust 포팅본, 같은 API)

Python 대신 Rust 백엔드를 쓸 수 있다 (포팅 진행 상황은 `RUST_PORT_PLAN.md`, 부품별 상태는 `backend-rs/parity/ledger.md`).

```bash
cd backend-rs
cargo run --offline                # http://localhost:8000 (.env는 backend/.env를 읽음)
cargo test --offline               # 테스트 (DB 없이 실행됨)
cargo test --offline -- --ignored  # 실DB 라이브 테스트 (TEST_DATABASE_URL 필요)
```

적재 스크립트는 `cargo run --offline --bin <이름> -- [인자]`로 같은 인자로 돈다:
`ingest_e_drug` · `ingest_dur` · `ingest_animal_csv` · `ingest_pill_id` ·
`backfill_ingredients` · `backfill_narcotic`, 모델 준비는 `ensure_models`.
`setup_db.py`와 `start_llm.sh`/`start_llm.ps1`은 언어와 무관해 Python·셸 그대로 쓴다.
`chat_eval.py`도 Python 그대로 두고 Rust 백엔드를 대상으로 돌린다.

#### Windows에서 Rust 백엔드 쓰기 (실행 검증은 10단계에서)

```powershell
winget install Rustlang.Rustup    # 최초 1회, 설치 후 터미널을 다시 연다
cd backend-rs
cargo run --release --offline             # http://localhost:8000
cargo run --release --offline --bin ensure_models   # 모델 준비 (ini + 받기·올리기)
.\scripts\start_llm.ps1                   # llama 서버 직접 켜기 (백엔드 자동 실행 대신)
python ..\scripts\setup_db.py --check     # DB 상태 확인 (Python 그대로)
```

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

백엔드는 기본으로 실제 AI를 쓴다(macOS·Linux는 켜질 때 llama 서버를 자동으로 띄움). LLM 서버 없이 돌리려면 `.env`에 `MOCK_LLM=true`.

```bash
brew install llama.cpp      # 최초 1회 (macOS)
./scripts/start_llm.sh      # http://127.0.0.1:8080, 터미널을 차지하므로 켜 둔다
```

`MOCK_LLM=false`(AI를 실제로 씀)면 직접 켜지 않아도 된다. 백엔드가 켜질 때 llama 서버가 꺼져 있으면 대신 띄우고(로그 `.llm/llama-server.log`), 이미 떠 있으면 그대로 쓴다. 그다음 기본 모델 2개(bge-m3·채팅 모델)와 화면에서 고를 수 있는 MedGemma 2 E4B(`LLM_PRELOAD_EXTRA`, 기본 `medgemma2`)를 뒤에서 미리 올리고, 처음이면 이때 Hugging Face에서 받는다(MedGemma 2만 약 5.65GB, 받는 동안 첫 채팅은 시간 초과가 날 수 있음). 받지 않으려면 `.env`에 `LLM_PRELOAD_EXTRA=`(빈 값). 백엔드를 꺼도 llama 서버는 계속 켜져 있다 (Windows는 `scripts/start_llm.ps1`을 창 없이 띄우므로 `winget install llama.cpp`로 llama-server를 먼저 설치).

```bash
cd backend
uv run python -m app.core.llm_server status   # 떠 있는지
uv run python -m app.core.llm_server stop     # 자동으로 띄운 llama 서버 끄기 (일부러 끈 것은 백엔드가 다시 켜지 않음, 다시 켜기는 start)
uv run python -m app.core.llm_server preload  # 기본 모델 2개 + LLM_PRELOAD_EXTRA 받기·올리기 (백엔드가 켜질 때 자동으로 함)
```

Windows (PowerShell):

```powershell
winget install llama.cpp    # 최초 1회, 설치 후 터미널을 다시 연다
.\scripts\start_llm.ps1      # http://127.0.0.1:8080
```

- 임베딩(bge-m3) 서버를 **따로 띄우지 않는다** (예: 8081 단독 서버 X). 약 검색 적재·검색도 같은 8080에 `"model": "bge-m3"`로 요청한다.

- 라우터 모드로 **포트 하나(8080)** 만 쓴다. 요청의 `"model"` 값(`medgemma`·`medgemma2`·`lfm3` = 채팅, `bge-m3` = 임베딩)에 따라 필요한 모델을 올린다.
- 기본은 한 번에 모델 하나만 올리고 교체한다. 교체마다 수 초가 걸리며, 메모리가 넉넉하면 `LLM_MODELS_MAX=2 ./scripts/start_llm.sh`로 둘 다 올려 둔다.
- 모델 목록·옵션은 `scripts/llm-models.ini`. 처음 요청할 때 Hugging Face에서 모델을 받는다(MedGemma 4B 약 2.5GB + 이미지용 약 0.8GB, MedGemma 2 E4B 약 5.65GB, LFM3-VL-2B(Q8_0) 약 2GB대, bge-m3 약 0.6GB).
- 확인: `curl localhost:8080/models` (모델 목록과 `loaded`/`unloaded` 상태)
- 채팅 모델은 기본값이 `CHAT_MODEL`이고, 채팅 화면 머리말에서 질문마다 바꿀 수 있다(고른 값은 브라우저에 기억). 다른 모델을 고르면 그 답 앞에 모델을 갈아 끼우는 시간(몇 초)이 든다.

#### 4-1. 새 채팅 모델 추가하기 (팀원용)

채팅 프롬프트는 **공통 프롬프트**(`backend/app/prompts/common.py`, 모든 모델이 같이 씀) + **모델별 세부 프롬프트**(`backend/app/prompts/<모델>.py`, 공통과 다른 것만)로 나뉜다. 안전 규칙(근거 없는 숫자·단정·복용량 권유 차단, 응급 안내 등)은 `backend/app/rules/`에 있어 모델과 상관없이 그대로 적용된다.

1. **llama 서버에 모델 등록** — `scripts/llm-models.ini`에 섹션을 넣는다. 섹션 이름이 모델 이름(`CHAT_MODEL`, 채팅 화면의 모델 id)이 된다.
   ```ini
   [mymodel]
   hf-repo = <Hugging Face 저장소>:<양자화, 예: Q4_K_M>
   c = 4096
   jinja = true
   mmproj-auto = false   ; 이미지 입력용 파일이 필요 없으면 받지 않음
   reasoning = off       ; 생각(thinking) 기능이 있는 모델이면 꼭 끈다
   ```
   - 생각 기능이 켜진 모델(예: Gemma 4 기반 MedGemma 2)은 영어 생각 글이 출력 한도를 다 써서 **답이 비거나 잘린다** → `reasoning = off`.
   - 메모리 16GB면 Q4 기준 약 8GB 이하 모델을 권한다(임베딩·브라우저·DB와 같이 돌아감).
   - 저장 후 llama 서버를 다시 켠다: `cd backend && uv run python -m app.core.llm_server stop` → 백엔드 재시작(자동으로 다시 띄움). `curl localhost:8080/models`에 이름이 보이면 된다.
2. **세부 프롬프트 파일** — `backend/app/prompts/mymodel.py`. 처음엔 공통 그대로 시작하고, 시험해 보며 다른 부분만 덮어쓴다.
   ```python
   from app.prompts.base import build_prompts

   MYMODEL = build_prompts(
       model="mymodel",          # llm-models.ini 섹션 이름과 같게
       label="My Model 7B",      # 채팅 화면 모델 고르기에 보일 이름
       plan_observation_limit=400,  # 계획 단계에 넣을 도구 결과 길이(문맥이 크면 늘림, 4096이면 400)
       # 필요하면 공통 칸을 덮어씀: answer_head=..., overview=..., answer_tail=...
   )
   ```
   - 덮어쓸 수 있는 칸 이름과 역할은 `backend/app/prompts/base.py`의 `ChatPrompts`에 주석으로 있다(계획 `plan`, 답변 `answer_head`·`answer_tail`, 항목별 정리 `overview`, 증상 답 `symptom_rule`, 요약 `summary` 등). 없는 칸 이름을 쓰면 바로 오류가 난다.
   - `answer_tail`(도구 결과 뒤에 핵심 지시를 한 번 더)은 작은 모델용이라 공통에 없다. 지시를 잊는 모델이면 `medgemma.py`의 것을 가져다 쓴다.
   - **공통 문장(`common.py`)은 고치지 않는다.** 고치면 등록된 모든 모델의 답이 바뀐다. 모델 하나 때문이면 세부에서 덮어쓴다.
3. **등록** — `backend/app/prompts/__init__.py`의 `PROMPTS`에 넣는다. 등록하면 채팅 화면 모델 고르기에 바로 나온다(llama 서버 설정에 없으면 '설치 안 됨'으로 흐리게). 등록하지 않은 모델은 시험하지 않은 프롬프트로 답하지 않도록 채팅이 오류를 낸다.
4. **시험** — 채팅 화면에서 새 모델을 골라 물어보고, 질문 세트로 기존 모델과 비교한다.
   ```bash
   python3 scripts/chat_eval.py               # 전체 (질문 34개, 수십 분)
   python3 scripts/chat_eval.py --only <id>   # 몇 개만
   python3 scripts/chat_eval.py --model mymodel                 # 새 모델로 전체 (.env는 그대로)
   python3 scripts/chat_eval.py --model mymodel --only <id>     # 새 모델로 몇 개만
   ```
   `--model`을 빼면 기본 모델(`CHAT_MODEL`)로 묻는다. 같은 질문을 두 모델로 돌려 보고서를 나란히 비교한다(파일 이름 끝에 모델 이름이 붙음). 보고서는 `eval-results/`. 답이 비면 1번의 `reasoning = off`, 항목별 정리('약 이름 뭐야?')가 글 답으로 넘어가면 `overview`, 지시문이 답에 섞이면 `answer_head`를 먼저 본다.
5. **기본 모델로 쓰려면** — `backend/.env`의 `CHAT_MODEL=mymodel` 후 백엔드 재시작(처음이면 시작할 때 모델을 받는다). 팀 기본값을 바꾸는 건 팀과 정하고 `ai-md/decisions.md`에 적는다.

### 5. 약 검색 데이터 (실제 연동)

약 검색은 공공 API에서 받은 약 정보를 DB에 쌓고, bge-m3로 임베딩해 pgvector로 찾습니다. mock으로 두면 이 절은 건너뛰어도 됩니다.

#### 5-1. 저장소를 받은 뒤 (매번)

```bash
git pull --rebase
cd backend && uv sync && uv run alembic upgrade head   # 0005(허가정보 항목)·0006(허가 상태)·0008(병용금기 저장·채팅 대화 기록)·0009(두 갈래 합침) 등 새 마이그레이션 반영
```

#### 5-2. `backend/.env` 설정

공공데이터포털에서 API마다 활용신청 후 받은 키를 넣습니다. 키는 `.env`에만 두고 커밋하지 않습니다.

```ini
MOCK_EMBEDDING=false      # 실제 임베딩 서버 사용
MOCK_DRUG_DB=false        # 약 목록·검색을 DB에서
LLM_BASE_URL=http://127.0.0.1:8081/v1   # 임베딩 서버 주소 (Windows는 localhost 대신 127.0.0.1)
DATA_GO_KR_API_KEY=...    # 식약처 e약은요 (15075057)
E_DRUG_API_URL=https://apis.data.go.kr/1471000/DrbEasyDrugInfoService/getDrbEasyDrugList
DUR_API_URL=https://apis.data.go.kr/1471000/DURPrdlstInfoService03
DUR_API_KEY=...           # 식약처 DUR 품목정보 (15059486)
ANIMAL_API_URL=https://api.odcloud.kr/api
ANIMAL_API_KEY=...        # 농림축산검역본부 동물의약품 허가결과정보 (3037261)
ANIMAL_API_PATH=          # 비우면 3037261의 2019-09-30 자료. 최신 15112723을 신청했으면 15112723/v1/uddi:1747c22b-7e47-4f72-a5c3-978100066f96
```

#### 5-3. 임베딩 서버 (bge-m3, llama.cpp)

macOS/Linux는 4절의 `./scripts/start_llm.sh`(포트 8080, 이때 `LLM_BASE_URL=http://127.0.0.1:8080/v1`). Windows는 [llama.cpp 릴리스](https://github.com/ggml-org/llama.cpp/releases)의 `llama-*-bin-win-cpu-x64.zip`과 모델 `gpustack/bge-m3-GGUF`의 `bge-m3-Q8_0.gguf`(약 635MB)를 받아 임베딩만 띄웁니다.

```bash
llama-server -m <경로>/bge-m3-Q8_0.gguf --embedding --pooling cls -c 8192 -b 8192 -ub 8192 --host 127.0.0.1 --port 8081
curl http://127.0.0.1:8081/health   # {"status":"ok"}
```

#### 5-4. 데이터 적재 (선택, 수동 실행. backend 폴더에서, 멈춰도 다시 실행하면 이어서 진행)

> 임베딩 서버를 켜도 적재는 자동으로 돌지 않습니다. 평소에는 **통합 검색에서 엔터·검색 버튼을 누를 때만** 공공 API에서 그 약을 가져와 저장합니다. 일괄 적재는 공공 API를 계속 불러 검색을 느리게 하므로, 필요할 때만 직접 실행하세요.

| 데이터 | 명령 | 건수·시간 |
|---|---|---|
| 사람 약 — e약은요 | `uv run python -m scripts.ingest_e_drug` (`--pages 2`, `--name 타이레놀`로 일부만) | 약 4,700건, CPU에서 수 시간 |
| 사람 약 — DUR 품목정보 | `uv run python -m scripts.ingest_dur` | 약 23,500건, 밤새 |
| 동물용 약 — 허가 현황 CSV | `uv run python -m scripts.ingest_animal_csv data/animal/<파일>.csv` (`--no-embed`면 저장만) | 약 8,200건, 저장 몇 초 + 임베딩 1시간 안팎 |
| 동물용 약 — 옛 허가결과 CSV(2019, 선택) | 2023 파일 다음에 `uv run python -m scripts.ingest_animal_csv data/animal/<옛 파일>.csv --unlisted` | 2019에만 있는 약 약 630건, '허가 취소 가능'으로 표시 |

- 동물용 약 CSV: 공공데이터포털 **'농림축산검역본부 동물용의약품등 품목 등록현황'**(2023) CSV를 받아 `backend/data/animal/`에 둡니다(저장소에는 올리지 않음, cp949 그대로). 동물용의약품·의약외품만 넣고 의료기기는 뺍니다. CSV에 적응증이 없어 상세 화면에는 '허가정보'(구분·성분·업종·허가번호·허가일·업체)만 나옵니다.
- 사람 약은 같은 품목기준코드면 한 약으로 합칩니다. e약은요가 기본, DUR은 '주의사항'(임부금기·노인주의 등)을 보태고 e약은요에 없는 약(전문의약품 등)을 채웁니다.
- 적재를 하지 않아도 검색됩니다. 통합 검색이 저장된 정보에 없는 약만 공공 API에서 불러 바로 저장합니다.

#### 5-5. 약 검색 화면 동작

| 탭 | 동작 |
|---|---|
| 통합 검색 | 사람 약 / 동물용 약을 고른 뒤 검색. **저장된 정보에 제품명이 맞는 약이 있으면 바로 보여 주고 끝**(0.5초 안팎). 없을 때만 공공 API(사람: e약은요·DUR, 동물: 검역본부)를 **동시에 불러 먼저 응답한 것부터 화면에 붙입니다**(API마다 최대 10초, 같은 검색은 10분 기억)(스트리밍, `GET /api/v1/search/stream`, NDJSON). 새 약은 바로 저장하고 DUR 상세·임베딩은 뒤에서 채웁니다. 문장 검색(예: 속이 더부룩할 때)이나 API에 없는 검색어는 저장된 내용에서 의미 검색 |
| 사람 약 / 동물용 약 | DB에 적재된 약만 제품명으로 찾습니다 (최대 300건) |

- 검색은 엔터나 검색 버튼을 누를 때만 합니다. 탭을 오가거나 상세에서 "검색 목록으로" 돌아와도 탭마다 마지막 결과·페이지가 남습니다. 결과는 한 페이지 10개(처음·이전·번호·다음·끝).
- **동물용 약 허가 상태**: 2023 목록(CSV)에 있는 약은 `2023 허가 목록에 있음`. 실시간 API(2019년 자료)에서만 찾은 약은 `2023 허가 목록에 없음`으로 저장하고 화면에 **"허가 취소 가능"** 표시를 붙입니다. 실제 취소 여부 자료는 없어 '최신 목록에 없음'만 알려 줍니다.
- 공공 API 응답이 1~50초로 들쭉날쭉합니다. 적재 스크립트가 같은 API를 쓰는 동안은 더 느릴 수 있습니다.

#### 5-6. 병용금기 (사람 약 상세 화면)

사람 약 상세 화면 아래에 **병용금기**(이 약과 함께 먹으면 안 되는 성분)를 보여 줍니다. 식약처 DUR `getUsjntTabooInfoList03`(병용금기 정보조회)을 품목기준코드로 부르므로 `.env`에 `DUR_API_URL`, `DUR_API_KEY`가 있어야 합니다(없거나 mock이면 501).

- **조회한 약만 DB에 저장**합니다. 전체(약 79만 건)는 적재하지 않습니다.
  - 상세 화면을 열면 먼저 DB를 보고, 저장된 게 있으면 API를 부르지 않고 바로 보여 줍니다.
  - 없을 때만 DUR API를 불러(첫 조회 10~15초) 저장합니다. 30일이 지나면 다시 조회해 통째로 바꿉니다.
  - 백엔드를 다시 켜도 남습니다.
- API는 상대 '제품'마다 한 줄이라 같은 성분이 수십 줄 반복됩니다. 그래서 **상대 성분·금기 사유별로 묶어** 저장하고, 화면에는 예시 제품 3개와 "외 N개 더 보기"를 보여 줍니다(예: 클래신건조시럽 264건 → 17개 성분). 한 약에 1,000건이 넘으면 앞 1,000건만 받고 "일부만 보여 줌"을 표시합니다.
- API: `GET /api/v1/drugs/human/{id}/combo-taboos`
- 저장 테이블(마이그레이션 0008, 받은 뒤 `uv run alembic upgrade head` 한 번):

| 테이블 | 내용 |
|---|---|
| `drug_combo_taboos` | 약마다 상대 성분 하나가 한 줄: 성분(한글·영문), 금기 사유, 그 성분이 든 제품 목록 |
| `drug_combo_taboo_fetches` | 약마다 조회 시각·API 전체 건수·일부만 받았는지. 병용금기가 0건인 약도 기록해 다시 부르지 않음 |

### 6. AI 채팅 대화 기록 (F07)

AI 채팅 대화는 계정별로 DB에 저장됩니다. 다른 기기에서 로그인해도 내 대화 목록이 보이고, 답변 중에 새로고침해도 서버가 답을 끝까지 만들어 저장합니다.

- 저장 테이블(마이그레이션 `0008_chat_history`). 저장소를 받은 뒤 한 번 실행합니다:

```bash
cd backend && uv run alembic upgrade head
```

| 테이블 | 내용 |
|---|---|
| `chat_conversations` | 대화방. 사용자별, 제목은 첫 질문 |
| `chat_messages` | 질문·답 한 줄씩. 답 상태 pending(만드는 중)/done/error, 근거·단계는 `extra`(JSONB). 사진·OCR 원문은 저장하지 않음 |

- 병용금기(5-6절)도 같은 날 0008을 만들어서 `0009_merge_combo_chat`이 두 갈래를 합칩니다. 어느 쪽 0008까지 올린 DB든 `alembic upgrade head` 한 번이면 0009까지 올라갑니다.
- 확인: `uv run alembic current` → `0014_user_id_int (head)`. 테이블은 `psql -d ufill -c '\dt chat_*'`.
- 테이블이 없으면 채팅 화면의 대화 목록이 비어 있고 질문할 때 오류가 납니다. 업그레이드 뒤 백엔드를 다시 켜세요.
- 백엔드를 다시 켜면 만들던 답은 error로 바뀝니다("답변을 만들지 못했어요 — 다시 물어봐 주세요").

### 7. 약 봉투 사진 분석 (F05, Surya OCR)

`.env`를 바꾸지 않으면 가짜(mock) 결과가 나옵니다. 실제로 사진을 읽으려면 아래 3가지를 합니다. 하나라도 빠지면 분석할 때 오류가 납니다.

1. **모델 파일 받기 (처음 1회, 약 840MB)** — [datalab-to/surya-ocr-2.5-gguf](https://huggingface.co/datalab-to/surya-ocr-2.5-gguf)의 `surya-2.5-Q8_0.gguf`, `surya-2.5-mmproj.gguf` 두 파일을 `~/models/surya/`(macOS·Linux) 또는 `%USERPROFILE%\models\surya\`(Windows)에 둡니다.
   ```bash
   # macOS·Linux
   uvx --from huggingface_hub hf download datalab-to/surya-ocr-2.5-gguf surya-2.5-Q8_0.gguf surya-2.5-mmproj.gguf --local-dir ~/models/surya
   # Windows (Git Bash)
   uvx --from huggingface_hub hf download datalab-to/surya-ocr-2.5-gguf surya-2.5-Q8_0.gguf surya-2.5-mmproj.gguf --local-dir "$USERPROFILE/models/surya"
   ```
2. **서버 켜기 (매번, 창을 열어 둠)** — llama.cpp `llama-server` 필요(4절), 포트 8112
   - macOS·Linux: `./scripts/ocr_bench/start_surya_server.sh` (맥은 GPU를 씀, CPU로만: `SURYA_CPU=1 ./scripts/ocr_bench/start_surya_server.sh`)
   - Windows: `scripts\ocr_bench\start_surya_server.bat` (CPU로 실행)
   - 두 스크립트는 옵션이 같습니다. 직접 칠 때 `--special`(빠지면 결과가 깨짐)과 `--alias datalab-to/surya-ocr-2.5`(빠지면 백엔드가 거부)를 빼먹지 마세요
   - 확인: `curl http://127.0.0.1:8112/health` → `{"status":"ok"}`
3. **`backend/.env` 설정** 후 백엔드 다시 켜기
   ```env
   MOCK_OCR=false
   OCR_BASE_URL=http://127.0.0.1:8112/v1
   ```

- 사진 한 장에 30초~1분 걸립니다(처음 보는 사진은 첫 글자까지 20초 남짓). 화면에 단계와 읽은 줄 수가 보입니다.
- 읽은 약 이름을 공공 API(e약은요·DUR·의약품 제품 허가정보)에서 찾으려면 `DATA_GO_KR_API_KEY`, `DUR_API_URL`·`DUR_API_KEY`가 필요합니다(5-2절, 허가정보 주소 `DRUG_PERMIT_API_URL`은 기본값이 있음). 없으면 우리 약 데이터에서만 찾습니다.
- 채팅의 사진 첨부는 이 설정을 따르지 않습니다(아직 mock).

### 매일 켤 때(요약)

```bash
python3 scripts/setup_db.py --check                  # DB 살아있는지 (응답 없으면 1절 참고)
cd backend && uv run uvicorn app.main:app --reload   # 터미널 1
cd frontend && npm run dev                            # 터미널 2
# 약 검색을 실제로 쓸 때: 임베딩 서버도 켠다 (5-3절)
# 약 봉투 사진을 실제로 읽을 때: Surya 서버도 켠다 (맥 ./scripts/ocr_bench/start_surya_server.sh, Windows .bat, 7절)
```

→ http://localhost:5173 접속. API 문서는 http://localhost:8000/docs.

## 환경 변수 (`backend/.env`)

| 변수 | 설명 |
|---|---|
| `POSTGRES_USER`, `POSTGRES_PASSWORD`, `POSTGRES_DB` | DB 계정 정보 |
| `DATABASE_URL` | `postgresql+psycopg://...` 접속 문자열 |
| `LLM_BASE_URL` | llama-server 라우터 주소 (포트 하나, `scripts/start_llm.sh`) |
| `CHAT_MODEL`, `EMBED_MODEL` | 라우터에 보낼 모델 이름 (`scripts/llm-models.ini`의 섹션 이름) |
| `EMBEDDING_DIM` | 임베딩 차원 (`drug_chunks.embedding`) |
| `MOCK_LLM`, `MOCK_EMBEDDING`, `MOCK_DRUG_DB`, `MOCK_WEB` | 부분별 mock 전환. **적지 않으면 실제**, 서버가 없는 부분만 `true` (임베딩은 비우면 `MOCK_LLM`을 따름). 예전 `USE_MOCK`은 없앰(남아 있어도 무시) |
| `DATA_GO_KR_API_KEY`, `E_DRUG_API_URL` | 식약처 e약은요 키·주소 |
| `DUR_API_URL`, `DUR_API_KEY` | 식약처 DUR 품목정보 주소·키 |
| `ANIMAL_API_URL`, `ANIMAL_API_KEY`, `ANIMAL_API_PATH` | 검역본부 동물의약품 허가 현황 (odcloud) |
| `MOCK_OCR` | `true`면 사진 OCR(약 봉투 분석·채팅 사진 첨부)이 mock. 적지 않으면 Surya 서버 |
| `OCR_BASE_URL`, `OCR_MODEL`, `OCR_TIMEOUT_SECONDS` | Surya 서버 주소(`http://127.0.0.1:8112/v1`)·모델 이름·타임아웃 (7절) |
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
    dependencies.py      부분별 mock 설정(MOCK_*)에 따라 provider·repository 구현을 골라 주입
    routers/             API 하나당 파일 하나 + health.py
    services/            기능 로직 (순수 함수, FastAPI·DB 의존 없음)
    repositories/        DB 읽기·쓰기 (Protocol + 메모리 구현 + SQL 구현 자리)
    rules/               판정: interaction_rules.py, intake_limits.py
    providers/           외부 연동: llm/, embedding/, ocr/, public_data/ + factory.py
    rag/                 chunker.py, indexer.py, retriever.py
    schemas/             Pydantic 요청·응답 모델
    db/                  database.py, models.py, vector.py
    core/                config.py(.env), errors.py(표준 오류), exceptions.py, logging.py
  alembic/               마이그레이션 (0001 테이블 + vector 확장 … 0006 허가 상태)
  scripts/               약 데이터 적재: ingest_e_drug.py, ingest_dur.py, ingest_animal_csv.py
  data/                  내려받은 CSV 두는 곳 (커밋하지 않음)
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
    pages/               Home, Search, DrugDetail, Medications, EnvelopeUpload, Interactions, Schedule
    styles/              index.css(Tailwind), classes.js
scripts/start_llm.sh     llama-server 라우터 실행 (포트 하나, 모델 교체)
scripts/llm-models.ini   라우터 모델 프리셋 (medgemma, medgemma2, lfm3, bge-m3)
ai-md/                   AI용 프로젝트 문서 (CLAUDE.md가 불러옴)
docs/                    사람이 읽는 문서 (기획 등)
```

## 설계 규칙

1. 모든 API 요청·응답은 Pydantic 모델로 정의하고, 성공 응답에는 `disclaimer` 필드가 항상 들어갑니다.
2. 오류는 `{code, message, status, request_id, details}` 형식입니다. 응답 헤더 `X-Request-ID`와 같은 값입니다.
3. 판정(약 조합 경고, 섭취량 합산)은 `rules/`가 맡고, AI는 설명 문장만 만듭니다.
4. `services/`와 `rules/`는 FastAPI와 DB를 import하지 않습니다. 저장소·외부 연동은 함수 인자로 받습니다. DB 코드는 `repositories/`에만 둡니다.
5. 외부 연동은 `base.py`(인터페이스) + `mock.py`로 만들고 부분별 `MOCK_<이름>`으로 전환합니다(적지 않으면 실제). 설정이 빠진 실제 구현은 `NOT_IMPLEMENTED`(501)를 돌려줍니다.

## 기능별 담당

| 번호 | 기능 | API | 화면 | 주요 파일 | 담당 |
|---|---|---|---|---|---|
| F01 | 개인 복약 정보 등록·조회 | `GET/POST /api/v1/medications` | 내 약 목록 | `services/medications.py`, `repositories/medications.py` | |
| F02 | 사람 약 정보 (e약은요·DUR, 실제) | `GET /api/v1/drugs/human[/{id}]` | 약 검색·상세 | `repositories/drugs.py`, `scripts/ingest_e_drug.py`, `scripts/ingest_dur.py` | |
| F03 | 동물용 약 정보 (검역본부, 실제) | `GET /api/v1/drugs/animal[/{id}]` | 약 검색 (탭) | `providers/public_data/animal_csv.py`, `animal_api.py`, `scripts/ingest_animal_csv.py` | |
| F04 | 건강기능식품 정보 (mock) | `GET /api/v1/supplements[/{id}]` | - (검색 탭에서 뺌) | `services/drugs.py` | |
| F05 | 약 봉투 사진 분석 | `POST /api/v1/ocr/envelope` | 약 봉투 사진 | `services/ocr.py`, `providers/ocr/` | |
| F06 | 통합 검색 (공공 API 실시간 + pgvector) | `GET /api/v1/search/stream`, `GET /api/v1/search` | 약 검색 (통합 탭) | `services/search.py`, `services/drug_loader.py`, `rag/` | |
| F08 | 병용금기 경고 (DUR) | `POST /api/v1/interactions` | 조합 확인 | `rules/interaction_rules.py` | |
| F09 | 효능군 중복 경고 (DUR) | `POST /api/v1/interactions` (같은 응답) | 조합 확인 | `rules/interaction_rules.py` | |
| F10 | 약·음식 주의 정보 | `GET /api/v1/foods?drug_id=` | 약 상세 하단 | `services/foods.py` | |
| F11 | 하루 복용 일정 정리 | `POST /api/v1/schedule` | 하루 일정 | `services/schedule.py` | |
| F12 | 복용 상태 요약 | `GET /api/v1/summary` | 홈 상단 카드 | `services/summary.py` | |
| F07 | AI 채팅 (생각하고 도구를 부르는 에이전트, 대화 기록 저장, 증상으로 약 찾기) | `WS /api/v1/chat/ws`, `GET/PATCH/DELETE /api/v1/chat/conversations`, `POST /api/v1/chat`, `POST /api/v1/chat/stream`, `POST /api/v1/chat/photo` | AI 채팅 | `services/chat/`, `services/chat_tools/`, `services/chat_jobs.py`, `repositories/chat_history.py`, `services/chat_photo.py`, `rules/chat_guard/`, `rules/symptoms.py`, `providers/llm/llamacpp.py`, `providers/drug_label/mfds.py`, `mcp_servers/encyclopedia.py`, `providers/web_search/mcp_client.py`, `providers/web_search/searxng.py` | 김우주 |
| 확장 | 식물용 약 정보 | `GET /api/v1/drugs/plant` (501) | - | `routers/drugs_plant.py` | |

## DB 테이블

| 테이블 | 내용 |
|---|---|
| `drugs` | 약 기본 정보 (종류 human/animal/supplement/plant, 제품명, 업체명, 품목기준코드, 사진, 성분, 약효 분류, 전문/일반·용도, 허가 상태, 출처, 수정일) |
| `drug_sections` | 약 정보 항목 (효능/사용법/주의사항/상호작용/부작용/보관법/허가정보), 출처별로 저장 |
| `drug_chunks` | 검색용 청크 + `embedding vector(EMBEDDING_DIM)` |
| `users` | 로그인 계정 (번호 `id`는 양수만, 아이디, 비밀번호 해시, 별명) |
| `revoked_sessions` | 로그아웃·탈퇴로 폐기된 세션 (같은 세션의 토큰을 모두 막음) |
| `medications` | 사용자별 복약 목록 (`user_id`는 `users.id`와 같은 숫자(양수만), 다른 사용자별 테이블도 같음). 직접 등록 + 심평원 가져오기 원본(조제일자·기관·용량·일수 등), `row_hash`로 중복 방지 |
| `care_visits` | 사용자별 진찰 기록 (진료일자·기관·진료과·상병·진료비 등), `row_hash`로 중복 방지 |
| `date_memos` | 사용자별 날짜 메모 (날짜당 하나) |
| `privacy_consents` | 민감정보 동의 기록 (`user_id`, `consent_key`=`health_info`, `version`, `agreed_at`). 행이 있으면 동의, 철회하면 행을 지움 |
| `drug_combo_taboos` | 병용금기 — 상세 화면에서 조회한 약의 상대 성분·사유·제품 (DUR, 30일마다 갱신) |
| `drug_combo_taboo_fetches` | 병용금기 조회 기록 (약마다 조회 시각·건수, 0건도 기록) |
| `chat_conversations` | AI 채팅 대화방 (사용자별, 제목은 첫 질문) |
| `chat_messages` | AI 채팅 말 (질문·답, 답 상태 pending/done/error, 근거·단계·사진 확인 카드는 `extra` JSONB). 사진 원본·OCR 원문은 저장하지 않음 |
| `interaction_rules` | DUR 규칙 (병용금기 / 효능군중복) |
| `ocr_jobs` | 봉투 사진 분석 기록 (원본 사진은 저장하지 않음) |

### 사용자 번호 변경 적용하기 (0014, 2026-12-15)

`medications`·`care_visits`·`privacy_consents`·`date_memos`의 `user_id`가 글자(VARCHAR)에서 **숫자(INTEGER, 양수만)**로 바뀌었고, `users.id`도 양수만 받습니다. 저장된 데이터는 그대로입니다. 최신 코드를 받은 뒤 한 번만 하면 됩니다.

1. 켜져 있는 백엔드를 끈다 (예전 코드는 바뀐 DB에서 오류가 난다).
2. 마이그레이션을 적용한다.

```bash
cd backend
uv run alembic upgrade head
uv run alembic current    # 0014_user_id_int (head) 이면 완료
```

3. 백엔드를 다시 켠다.

`invalid input syntax for type integer`나 `ck_..._user_id_positive` 오류로 멈추면 예전 시연용 값(`demo` 등)이 남아 있는 것입니다. 이때 DB는 바뀌지 않습니다. 아래처럼 남은 값을 찾습니다.

```bash
uv run alembic upgrade 0013_profile_to_user_id    # 칸 이름을 먼저 user_id로 맞춘다
```

```sql
SELECT 'medications' AS tbl, user_id, count(*) FROM medications WHERE user_id::text !~ '^[1-9][0-9]*$' GROUP BY user_id
UNION ALL SELECT 'care_visits', user_id, count(*) FROM care_visits WHERE user_id::text !~ '^[1-9][0-9]*$' GROUP BY user_id
UNION ALL SELECT 'privacy_consents', user_id, count(*) FROM privacy_consents WHERE user_id::text !~ '^[1-9][0-9]*$' GROUP BY user_id
UNION ALL SELECT 'date_memos', user_id, count(*) FROM date_memos WHERE user_id::text !~ '^[1-9][0-9]*$' GROUP BY user_id;
```

필요 없는 행이면 지우고(예: `DELETE FROM medications WHERE user_id = 'demo';`), 내 데이터면 `users.id` 번호로 고친 뒤 `uv run alembic upgrade head`를 다시 실행합니다.

이제 형 변환 없이 바로 JOIN할 수 있습니다.

```sql
SELECT u.login_id, p.* FROM privacy_consents p JOIN users u ON u.id = p.user_id;
```
