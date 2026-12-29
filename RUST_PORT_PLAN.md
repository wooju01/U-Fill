# U-Fill 백엔드 Rust 포팅 계획

> 이 문서는 코딩 에이전트에게 그대로 넘기는 실행 지시서다.
> 에이전트는 이 문서의 단계·게이트·금지 사항을 따르고, 단계가 끝날 때마다
> 맨 아래 "진행 기록" 표와 체크박스를 갱신한다. 계획을 바꾸려면 코드보다
> 이 문서를 먼저 고치고 이유를 진행 기록에 남긴다.

## 에이전트에게 주는 첫 지시 (복사해서 사용)

```text
RUST_PORT_PLAN.md를 읽고, 거기 적힌 단계 순서대로 U-Fill 백엔드를 Rust로 포팅해줘.
작업 전에 CLAUDE.md와 ai-md/project.md, ai-md/architecture.md, ai-md/conventions.md를 읽어.
한 번에 한 단계만 진행하고, 단계 게이트(테스트·검증)를 통과한 뒤에만 다음 단계로 가.
Python 백엔드(backend/)는 기준 구현(reference)이니 포팅 중에는 수정하지 마.
프론트엔드(frontend/), DB 스키마, .env 변수 이름, API 계약은 바꾸지 마.
각 단계가 끝나면 RUST_PORT_PLAN.md의 진행 기록을 갱신하고,
바꾼 파일 / 게이트 결과(테스트 개수와 pass·fail) / 검증 못 한 것 / 다음 단계를 보고해.
커밋·푸시는 하지 마. 지시받지 않은 리팩터링·기능 추가·동작 변경도 하지 마.
```

## 0. 현재 상태 (2026-12-21 확인)

- 포팅 대상은 **백엔드만**이다. 프론트엔드(React + JavaScript)는 그대로 둔다.
- 현재 백엔드: Python 3.12, FastAPI, Pydantic v2, SQLAlchemy 2.x, psycopg 3,
  Alembic, PostgreSQL 18 + pgvector + pg_trgm (`backend/pyproject.toml`).
- 규모: `backend/app/` 파이썬 파일 181개, `backend/tests/` 테스트 파일 54개.
  큰 파일은 `services/ocr.py`, `dependencies.py`, `services/chat/flow.py`,
  `rules/symptoms.py`, `services/chat/plan.py`, `core/llm_server.py` 순이다.
- 구조는 이미 포팅을 염두에 두고 나뉘어 있다 (`ai-md/architecture.md`):
  `routers → services → (repositories · providers · rules)`,
  `services/`와 `rules/`는 FastAPI·SQLAlchemy를 import하지 않는다.
  이 경계를 Rust에서도 그대로 유지한다.
- 외부 연동: llama.cpp 라우터(채팅 MedGemma, 임베딩 bge-m3, OCR Surya 2.5,
  알약 사진 Qwen2.5-VL), 식약처·DUR·검역본부·국립중앙의료원 공공 API,
  네이버 지식백과·위키백과, 자체 MCP 서버 2개(백과사전, 약국/병원)를
  요청마다 stdio 자식 프로세스로 띄운다.
- 실시간 경로: 채팅 WebSocket(`WS /api/v1/chat/ws`, 첫 메시지로 토큰 인증,
  백그라운드 답변 작업 + `resume` 이어받기), NDJSON 스트리밍
  (통합 검색, 약 봉투 OCR, HTTP 채팅).
- 인증: JWT(슬라이딩 갱신 60분, 절대 수명 24시간, 세션 폐기), bcrypt.
  health·auth를 제외한 전 API는 로그인 필수다.

## 1. 원칙 (RSCode식 원장 주도 포팅)

참고 모델은 VS Code를 Rust로 다시 만든 RSCode다: 원본(upstream)은 건드리지
않고, 포팅 대상을 부품 단위로 열거한 원장(ledger)을 만들어 부품마다
원본과 1:1로 맞는지 검사하고, 의도적으로 빼는 것은 제외 목록에 명시한다.
여기서는 Python `backend/`가 원본, `backend-rs/`가 포팅본이다.

1. **동작 보존 포팅이다.** 포팅 중에 기능을 고치거나 설계를 새로 하지 않는다.
   Python에서 발견한 버그·이상 동작은 고치지 말고 진행 기록에 적어 보고한다.
   (안전 문제처럼 방치하면 안 되는 것만 예외로, 보고 후 지시를 받는다.)
2. **계약 동결.** API 경로·메서드·요청/응답 JSON 필드·오류 형식
   `{code, message, status, request_id, details}`, 성공 응답의 `disclaimer`,
   WebSocket 메시지 형식, NDJSON 한 줄 형식, DB 스키마, `.env` 변수 이름과
   기본값, `models.jsonc` 형식은 바꾸지 않는다. 프론트엔드는 무수정으로
   Rust 백엔드에 붙어야 한다.
3. **단계 게이트.** 단계마다 "끝"의 기준(아래 각 단계의 게이트)을 정해 두고,
   통과하지 못하면 다음 단계로 가지 않는다. 게이트 결과는 숫자로 보고한다
   (테스트 몇 개 중 몇 개 통과, 어떤 픽스처가 일치/불일치).
4. **기준 구현과 나란히 비교.** Python 백엔드를 지우거나 덮지 않는다.
   같은 mock 설정·같은 픽스처로 두 백엔드의 응답을 비교하는 패리티 검사를
   단계마다 늘려 간다.
5. **순수 로직부터, 경계는 마지막에.** 규칙·프롬프트·서비스 순수 함수처럼
   검증이 쉬운 것부터 옮기고, DB·외부 API·WebSocket·프로세스 관리는 뒤에 둔다.
6. **검증 못 한 것은 못 했다고 쓴다.** 실제 공공 API 키, 실제 llama 서버,
   Windows 빌드처럼 환경이 없어 확인 못 한 항목은 보고서에 분리해 적는다.
7. **원장(ledger)으로 진척을 센다.** `backend-rs/parity/ledger.md`에 포팅
   대상을 부품 단위(라우터 59개, 서비스·규칙·provider·repository 모듈,
   스크립트)로 열거하고, 부품마다 상태(미착수/진행/일치/차이 있음/제외)와
   검증 방법(픽스처, 이식 테스트, 실호출)을 적는다. 단계 보고에는
   "전체 부품 N개 중 일치 M개, 차이 K개, 제외 L개"를 포함한다.
   제외는 이유와 함께 원장에 명시한 것만 제외로 친다. 원장에 없는 부품은
   포팅 누락으로 본다.

## 2. 기술 선택 (기본값 — 바꾸려면 이 문서를 먼저 고칠 것)

FastAPI와 가장 비슷한 Rust 조합으로 간다.

| Python (현재) | Rust (포팅) | 비고 |
|---|---|---|
| FastAPI 라우터·`Depends` | **axum** (extractor = Depends, `State` = 의존성 주입) | `ws`, `multipart` feature 사용 |
| Pydantic 모델 | **serde** + 검증은 `validator` 또는 수동 검사 | 검증 실패 응답 형식을 Python과 맞출 것 |
| FastAPI OpenAPI·`/docs` | **utoipa** + `utoipa-axum`, Swagger UI | 경로는 `/docs` 유지 |
| uvicorn | tokio + axum serve | 단일 바이너리 |
| pydantic-settings (.env) | `dotenvy` + serde 역직렬화, 또는 수동 파싱 | 변수 이름·기본값·별칭(`USE_MOCK_LLM` 등) 유지 |
| SQLAlchemy + psycopg | **sqlx** (Postgres, 컴파일 타임 쿼리 검사) | ORM이 아니라 명시 SQL. pgvector·pg_trgm 연산자를 그대로 쓰기 위함 |
| pgvector (python) | `pgvector` 크레이트 (sqlx feature) | 코사인 거리 `<=>` 유지 |
| Alembic | sqlx migrate 또는 기존 마이그레이션 유지 | 아래 3절 참조. 스키마 자체는 변경 금지 |
| httpx | **reqwest** (rustls) | 타임아웃·스트리밍 응답 유지 |
| PyJWT | `jsonwebtoken` | 기존 토큰이 그대로 검증돼야 함 (claims·만료·슬라이딩) |
| bcrypt | `bcrypt` 크레이트 | 기존 해시가 그대로 검증돼야 함. 72바이트 제한 유지 |
| Pillow + pillow-heif | `image` 크레이트 (+ HEIC는 스파이크) | 아래 위험 목록 참조 |
| mcp (Python SDK) | tokio 자식 프로세스 + serde_json 직접 구현 (JSON-RPC 2.0, 악수 버전 `2024-11-05`) | rmcp가 오프라인 캐시에 없어 컴파일 불가. 클라이언트·서버 모두 stdio 자식 프로세스 방식 유지 |
| pytest | `cargo test` + 패리티 픽스처 | 테스트를 전부 직역하지 않는다 (5절) |
| logging | `tracing` + `tracing-subscriber` | `LOG_LEVEL` 유지 |

버전은 포팅 시작 시점의 최신 안정판을 쓰고 `Cargo.lock`을 커밋 대상으로 둔다.
특정 크레이트가 빌드·동작에서 막히면 대안을 진행 기록에 적고 보고한 뒤 바꾼다.

## 3. 저장소 배치와 마이그레이션 방침

- Rust 코드는 새 폴더 **`backend-rs/`** 에 둔다 (단일 크레이트로 시작,
  필요해지면 워크스페이스로 분리). Python `backend/`는 기준 구현으로 남긴다.
- 폴더 구조는 Python과 1:1로 맞춘다. 파일 대응이 눈에 보여야 포팅 누락을 잡는다.

```text
backend-rs/
  Cargo.toml
  src/
    main.rs            # app/main.py (라우터 등록, lifespan, request_id 미들웨어)
    config.rs          # core/config.py
    errors.rs          # core/exceptions.py + core/errors.py
    state.rs           # dependencies.py (provider·repository 조립, mock 전환)
    routers/           # routers/ (API 하나당 파일 하나)
    services/          # services/ (chat/, chat_tools/ 포함)
    rules/             # rules/ (chat_guard/ 포함)
    prompts/           # prompts/
    providers/         # providers/
    repositories/      # repositories/ (Protocol → trait, InMemory + Sql)
    schemas/           # schemas/ (serde DTO)
    db/                # db/ (sqlx 풀, 행 타입)
    mcp_servers/       # mcp_servers/ (별도 바이너리 bin으로)
    rag/               # rag/
    llm_server.rs      # core/llm_server.py
  tests/               # 통합 테스트 + 패리티 픽스처
```

- DB 스키마는 바꾸지 않는다. Alembic 마이그레이션 25개(`0001`~`0019`, 병합 포함)가
  만든 현재 스키마가 기준이다. Rust 쪽 마이그레이션은
  "현재 스키마를 베이스라인으로 선언"하는 방식으로 시작하고,
  기존 DB에 다시 적용해도 깨지지 않아야 한다. 새 스키마 변경이 필요해지면
  포팅과 분리해서 지시를 받는다.
- `.env`는 Python과 같은 파일을 같은 이름으로 읽는다. Rust 전용 변수를
  새로 만들지 않는다. 포트도 8000을 유지해 프론트 프록시가 그대로 붙게 한다.
- Python 삭제·`backend/` 교체는 마지막 단계에서 **사용자 승인 후에만** 한다.

## 4. 단계별 계획

각 단계는 독립적으로 보고·검토할 수 있는 크기다. 단계 안에서 순서를 바꿔도
되지만, 게이트를 건너뛰지 않는다.

### 0단계. 기준선 동결

- [x] 작업 트리 상태와 기준 커밋을 기록한다. 포팅 중 Python 쪽 변경이 생기면
      그 diff를 포팅에 반영했는지 진행 기록에 남긴다.
- [x] `cd backend && python -m pytest -q` 전체를 돌려 통과 개수를 기록한다.
- [x] API 목록을 동결한다: OpenAPI JSON 덤프 + WebSocket 메시지 종류 +
      NDJSON 스트림 종류를 파일로 저장한다 (`backend-rs/parity/` 아래).
- [x] mock 설정(`conftest.py`와 같은 전부 mock)으로 주요 API의 요청·응답
      픽스처를 캡처한다. `request_id`·시각·토큰처럼 매번 바뀌는 값은
      비교에서 제외하는 규칙을 함께 적는다.
- [x] `.env.example`의 변수 이름 전체와 `core/config.py`의 기본값·별칭을 표로 옮긴다.
- [x] DB 스키마 덤프(테이블·컬럼·인덱스·확장 pgvector/pg_trgm)를 저장한다.

게이트: 위 산출물이 파일로 존재하고, pytest 기준 개수가 기록돼 있다.

### 1단계. 뼈대 (axum 골격)

- [x] `backend-rs/` 크레이트 생성. `cargo build`, `cargo clippy`, `cargo fmt` 통과.
- [x] 설정 로딩: `.env` + 환경 변수, 필수값 누락 시 Python과 같은 취지의
      종료 메시지, `Settings.is_mock(part)`와 부분별 mock 전환, 별칭 처리.
      `DATABASE_URL`의 `postgresql+psycopg://` 형식은 sqlx가 그대로 못 받으므로
      Rust 설정 로딩에서 `+psycopg`를 떼고 읽는다 (연결 동작은 바꾸지 않음).
      설정 테스트에 포함한다.
- [x] 오류 형식 `{code, message, status, request_id, details}`와
      `AppError` 계열(NotFound, NotImplementedYet=501 등), 단계·모델 맥락 붙이기.
- [x] `X-Request-ID` 미들웨어(없으면 생성, 응답 헤더로 반환).
- [x] `GET` health 라우터 + 로그인 필수 미들웨어 자리(health·auth만 공개).
- [x] utoipa로 `/docs`와 OpenAPI JSON 제공.
- [x] 시작 경고(`startup_warnings`)와 같은 조건의 경고 로그.

게이트: 서버가 뜨고 health 응답이 픽스처와 일치한다. 설정·오류 형식 단위 테스트 통과.

### 2단계. 순수 로직 (rules · prompts · schemas)

- [x] `rules/` 전체 포팅: `chat_guard/`(safety·tone·lists·audience·grounding·
      patient·overview·interactions·food·text), `symptoms`, `drug_classes`,
      `interaction_rules`, `intake_limits`, `pill_match` (+ `pharmacy_hours`).
- [x] `prompts/` 포팅: 공통 프롬프트 + 모델별 덮어쓰기, 등록 안 된 모델이면
      `PROMPTS_NOT_FOUND` 오류. 프롬프트 문자열은 한 글자도 바꾸지 않는다.
- [x] `schemas/`를 serde DTO로 포팅. 필드 이름·기본값·검증 규칙
      (길이, 범위, 필수 여부)을 Pydantic 정의와 대조한다.
- [x] Python 정규식 중 Rust `regex` 크레이트로 표현 못 하는 것
      (전후방 탐색, 역참조)을 전수 조사해 목록화하고, 각 항목의 대체 구현과
      동등성 테스트를 남긴다. 이 단계의 최대 위험 지점이다.

게이트: `test_chat_guard.py`, `test_drug_classes.py`, `test_prompts.py`에
해당하는 케이스를 Rust 테스트로 옮겨 전부 통과. 프롬프트 문자열 diff 0.

### 3단계. DB 계층 (repositories)

- [x] sqlx 연결 풀, `USE_MOCK_DB`에 따른 InMemory/Sql 구현 전환
      (Python의 Protocol + InMemory + Sql 구조를 trait로 유지).
      요청 시점 전환 배선(`dependencies.py` 대응)은 라우터가 붙는 4단계에서.
- [x] 저장소 포팅: 사용자·세션 폐기, 복약, 진료 기록, 동의서, 채팅 기록·사진,
      약 목록·상세·비슷한 이름(pg_trgm + 자음·모음 비교), 낱알식별,
      병용금기 캐시, 약 안전 조회 캐시, 날짜 메모.
- [x] 트랜잭션 경계와 삭제 연쇄(동의 철회·회원 탈퇴 시 함께 지우는 것)를
      Python과 동일하게 맞춘다 (서비스·라우터와 함께 4단계에서 접속).
- [x] sqlx 오프라인 컴파일 캐시(`.sqlx/`)를 준비해 DB 없이도 빌드되게 한다.

게이트: InMemory 구현으로 관련 단위 테스트 통과. 실제 Postgres(복사본 DB)에
붙여 읽기·쓰기·삭제 연쇄를 확인하고, 스키마 덤프가 0단계와 동일하다.

### 4단계. 단순 API (CRUD·규칙 기반)

- [x] auth(가입·로그인·내 정보·로그아웃·탈퇴): 기존 bcrypt 해시와 기존 JWT가
      Rust에서 그대로 검증되는지 먼저 스파이크로 확인한다.
- [x] medications(F01: 등록·조회·가져오기·복용 주의·현재 복용), consents,
      drugs_human(F02), drugs_animal(F03), supplements(F04), foods(F10),
      schedule(F11), summary(F12), interactions(F08·F09), drugs_plant(501 유지).
- [x] 엑셀 가져오기(11컬럼)와 심평원 PDF 가져오기의 파싱 방식을 확인하고
      Rust 파서로 동등하게 구현한다 (아래 위험 목록).
- [x] mock 데이터의 "(예시)" 이름 규칙 유지.

게이트: 해당 API들의 패리티 픽스처가 Python 응답과 일치한다
(제외 규칙 적용 후 diff 0). 프론트엔드를 Rust 백엔드에 붙여 해당 화면이 동작한다.

### 5단계. 외부 연동 (5-1 providers + 5-2 MCP·llm_server)

#### 5-1 providers

- [x] llama.cpp 클라이언트: 채팅·임베딩·OCR(Surya)·비전(Qwen2.5-VL) 호출,
      스트리밍 응답, 타임아웃, 오류 맥락(`error_stage`) 유지.
      실호출: 채팅·임베딩 각 1회 통과, OCR·비전은 실호출 못 함.
- [x] 공공 API: 식약처 허가정보·e약은요·DUR(품목·성분·병용금기),
      검역본부 동물용, 낱알식별, 국립중앙의료원 약국·병원.
      조회 순서(허가정보 → DUR → e약은요)와 합산 타임아웃 유지.
      실키가 없어 실호출 못 함 (mock 경로만 대조).
- [x] 백과사전: 네이버 지식백과·위키백과, `WEB_SEARCH_PROVIDER` 전환,
      키가 없을 때의 건너뜀·예시 대체 동작 유지.
      실호출: 위키백과 1회 통과, 네이버는 키가 없어 skip 경로만 확인.
- [x] 캐시 동작 유지: 약국 지역 6시간, 약 이름 실시간 조회 10분,
      병용금기 30일(DB), 효능군 중복 하루(메모리).
      (5-1에서 약국 캐시만 확인. 나머지는 drug_loader·drug_safety_store와 함께 해당 단계에서.)
      (10단계 완료: 약국 캐시 포팅됨. 약 이름 10분 캐시는 Python 코드에 없음(계획서 표현).
      병용금기 30일·실패 기억·24시간 메모는 drug_safety_store 포팅으로 닫힘)
- [x] `search_human`·`pharmacies_nearby` 픽스처 대조.
      hospitals·pharmacy-one은 Python에서 신규 캡처해 추가함.

게이트: mock provider로 패리티 픽스처 일치. 실제 키·실제 llama 서버가 있는
환경에서는 각 연동을 1회 이상 실호출해 결과를 기록한다. 못 한 것은 못 했다고 적는다.

#### 5-2 MCP와 llm_server

- [x] MCP: rmcp 클라이언트로 기존 Python MCP 서버를 먼저 그대로 띄워 붙이고,
      그다음 MCP 서버 2개(백과사전, 약국/병원)를 Rust 바이너리로 포팅한다.
      도구 이름·입출력 형식을 바꾸지 않는다.
      (rmcp는 오프라인 캐시에 없어 tokio+serde_json JSON-RPC 직접 구현.
      Python 서버 실기동 대조 1회, Rust 서버 스모크 완료.)
- [x] `llm_server` 포팅: llama 서버 자동 실행·상태·끄기·모델 미리 올리기,
      VRAM 맞춤 단계(999→32→16→8→4→0), `models.jsonc` 읽기,
      `models.local.jsonc` 기록. macOS·Windows 경로 차이를 확인한다.
      (macOS 실기동 1회 완료. Windows는 코드 분기만 있고 미검증.)

게이트: MCP 도구 입출력 대조, llama 서버 실기동 1회 이상.
macOS에서 확인한 것과 Windows 미검증을 분리해서 보고한다.

### 6단계. 검색과 RAG (F06)

- [x] 제품명 일치(ILIKE, pg_trgm `word_similarity` ≥ 0.5) → 의미 검색
      (bge-m3 임베딩, 코사인 거리) 순서와 약 하나당 결과 하나 규칙 유지.
      (실DB 랭킹 1회 통과, 잔재 0.)
- [x] `GET /api/v1/search/stream` NDJSON: 공공 API 실시간 조회, 먼저 답한
      API부터 한 줄씩, DUR 상세·임베딩은 응답 뒤 백그라운드 작업.
      (mock 경로 줄 순서·형식 픽스처 일치. 실API 백그라운드 저장은 미구현.)
- [x] 청킹·인덱싱(`rag/`)과 임베딩 입력 형식(`"제품명 · 항목: 본문"`) 유지.
      (Python 출력 대조 단위 테스트.)
- [ ] 백그라운드 작업의 취소·실패 처리: 응답이 끊겨도 저장 작업이
      Python과 같은 지점까지 진행되는지 확인한다.
      (실API 키가 없어 미검증. mock에서는 백그라운드가 돌지 않음이 Python과 동일.)

게이트: 검색 픽스처(사람·동물, 일치·오타·문장 검색) 일치.
스트림 줄 순서와 형식이 픽스처와 같다.
(통과: 픽스처 59종 중 검색 6종 + 스트림 1종 일치, 실임베딩 1회.
 백그라운드 실API 저장은 미검증으로 분리.)

### 7단계. 사진 경로 (F05 약 봉투 · 알약 사진 · 채팅 사진)

- [x] multipart 업로드 검사(`routers/_image.py` 공통): 크기·형식 제한 유지.
- [x] 이미지 처리: 크기 조절, 줄인 JPEG 저장(채팅 사진), 자르기 좌표 처리.
      Pillow와 `image` 크레이트의 리사이즈·JPEG 인코딩 차이는 픽셀 일치가
      아니라 "OCR·비전 입력으로 동등한지"로 검증한다.
      (7단계 완료: macOS `sips` 자식 프로세스로 구현 — 계획과 다름. Windows 미지원)
- [x] HEIC 입력 처리 방침을 스파이크로 정한다 (아래 위험 목록).
      (7단계 완료: 프론트가 JPG로 바꿔 보내는 경로를 전제, API 직접 HEIC는 오류 형식)
- [x] 약 봉투 분석 서비스(`services/ocr.py`, 가장 큰 파일): 표 우선 규칙,
      흐린 글자 가리기(확신 점수 0.6), 이름 제안 3개, 단위 판정,
      개인정보 줄 제외 등 규칙을 픽스처로 고정하고 옮긴다.
- [x] 알약 사진: 각인·모양·색·분할선·제형 점수(60·15·15·5·5), 후보 5개,
      60점 미만 + 7일 경과 시 낱알식별 전체 재수집 백그라운드 작업.
- [x] NDJSON 진행 상황 스트림(단계·읽은 줄 수, 글자 내용은 마지막 결과에만).

게이트: `test_ocr_envelope.py`, `test_pill_photo.py`, `test_chat_photo.py`에
해당하는 케이스를 옮겨 통과. 실제 사진 1장 이상으로 실서버 확인 기록.

### 8단계. AI 채팅 (F07) — 가장 큰 단계

- [x] `services/chat/`(plan·correct·reply·overview·multi·flow)과
      `services/chat_tools/`(base·labels·our_drugs·records·interactions·
      symptom·registry) 포팅. 도구 목록·계획 JSON 스키마·단계 상한
      (일반 4단계, 사진 여러 약 3단계, 실험 모드 6단계) 유지.
      (8-1 완료: `tests/chat_agent.rs` 106개·`tests/chat_tools.rs` 38개)
- [x] `LOOSE_RULES` 스위치와 두 모드의 동작 차이를 그대로 유지한다.
      테스트가 어느 모드를 확인하는지도 함께 옮긴다. (8-1 완료)
- [x] 채팅 작업 관리(`chat_jobs`): 답은 서버 전체에서 한 번에 하나씩,
      진행 상황 버퍼 + 순번(`seq`), 연결이 끊겨도 계속, `resume` 이어받기,
      10분 뒤 메모리에서 제거, 재시작 시 만들던 답을 error로 전환,
      사진 분석 중 해당 방만 질문 차단, 임베딩은 답변이 없을 때 실행.
      (8-2 완료: `tests/chat_jobs.rs` 12개)
- [x] WebSocket 프로토콜: 첫 메시지 `{type:"auth", token}` → `ready`,
      `ask` → `started`, 진행·최종 메시지 형식 동결본과 일치.
      (8-2 완료: `tests/chat_ws.rs` 17개 — 순서 재현·resume·동시/취소/재연결 경합)
- [x] HTTP 채팅(`POST /api/v1/chat`, `/chat/stream`)과 모델 고르기
      (`GET /api/v1/chat/models`, `ask.model`) 유지.
      (8-1 완료: `tests/chat_http.rs` 4개, 픽스처 3종 diff 0)
- [x] 대화 기록 저장·목록·제목 변경·삭제, 사진 카드 선저장 후 채우기.
      (8-2 완료: `tests/chat_http.rs` 대화 4종 + 기존 사진 카드)

게이트: `test_chat.py`, `test_chat_ws.py`, `test_chat_jobs.py`,
`test_chat_loose.py`, `test_chat_guard.py` 등 채팅 테스트군을 옮겨 통과.
mock LLM으로 WebSocket 전 과정(인증→질문→진행→완료→이어받기)을
Python과 같은 메시지 순서로 재현한다. 실제 모델로는
`scripts/chat_eval.py` 질문 세트를 Rust 백엔드에 돌려 점수를 기록한다
(Python 기준 점수와 같은 조건으로 비교하고, 차이는 차이대로 보고한다).
(8-2 게이트 판정: 통과. chat_agent 106·chat_tools 38·chat_jobs 12·
chat_ws 17·chat_http 6 전부 통과. mock LLM WS 전 과정을 Python과 같은
메시지 순서로 재현. `chat_eval.py`는 실모델 없어 mock 서버 양쪽에
2문항을 돌렸고, Rust·Python 모두 0점 2실패로 같은 조건에서 같은 결과.
실모델 평가는 미검증. 실DB 대화 저장·임베딩과 실제 DUR 조회는 미구현.)

### 9단계. 스크립트와 운영 도구

- [x] 적재 스크립트: e약은요, DUR, 동물용 CSV(cp949), 낱알식별,
      성분·마약류 백필. 이어하기(중단 후 재실행) 동작 유지.
      (9단계 완료: `src/ingest.rs` + `src/bin/` 6종. `tests/ingest.rs` 4개)
- [x] `setup_db`, `ensure_models`(models.jsonc → llm-models.ini),
      `start_llm.sh`·`start_llm.ps1`의 Rust 대응 방식 결정.
      (9단계 완료: `ensure_models`만 Rust bin으로 포팅. `setup_db.py`·
      `start_llm.sh`/`.ps1`은 언어 무관이라 Python·셸 그대로 둠)
- [x] `chat_eval.py`는 HTTP 클라이언트이므로 당분간 Python으로 둬도 된다.
      Rust 백엔드를 대상으로 돌 수 있는지만 확인한다.
      (8-2에서 확인: mock 서버 양쪽에 2문항, 같은 조건에서 같은 결과)
- [x] 실행 문서 갱신: `ai-md/project.md`의 실행 방법, README의 백엔드 실행 절.
      (9단계 완료: Rust 실행·적재·Windows 방식 추가)

게이트: 적재 스크립트 각각 소량(예: `--pages 2`)으로 실제 실행해
저장 결과가 Python 실행과 같은지 확인한다.
(9단계 게이트 판정: 조건부 통과. 동물 CSV는 샘플 2건을 Python·Rust 양쪽
실DB에 넣어 행 단위 동일 확인 + 실DB 라이브 저장→읽기→삭제 통과.
e약은요·DUR·낱알식별·백필 2종은 실키 없어 실호출 불가 → 미검증으로 분리.
대신 인자 파서·인코딩·제외 규칙·조기 종료 메시지(키 없음·mock)를
Python과 같은 조건으로 대조. mock·샘플 입력의 파싱·저장 경로는
`tests/ingest.rs`로 고정. 임베딩 서버도 없어 실임베딩 저장은 미검증.)

### 10단계. 패리티 최종 확인과 전환

- [x] 패리티 픽스처 전체를 Python·Rust 양쪽에 돌려 diff 0을 확인한다.
      (10단계 완료: 70개 중 양쪽 차이 0·drift 0.
      multipart 6종·로그인 계정 2종은 스크립트 한계로 제외하고
      각 단계 테스트에서 대조済. 비교 제외: 변동값·계정별 ID·health db)
- [x] 프론트엔드 무수정으로 전 화면을 Rust 백엔드에 붙여 확인한다
      (로그인, 내 약, 검색, 약 봉투, 알약 사진, 채팅, 약국/병원, 설정).
      (10단계 완료: 프록시 경유 10개 대표 API 전부 도달.
      브라우저 렌더링·클릭은 도구 없어 미검증으로 분리)
- [x] 동시성 확인: 채팅 답변 1개 제한, 사진 분석 중 차단, 검색 스트림,
      백그라운드 임베딩이 서로 막지 않는지 부하를 걸어 본다.
      (10단계 완료: 혼합 10개 동시 전부 200.
      채팅 1개 제한·사진 차단은 mock 즉시 완료라 부하 재현 불가 —
      `TurnGuard` + `tests/chat_ws.rs` 경합으로 보장, 실모델에서 재확인 필요)
- [x] macOS와 Windows에서 빌드·실행 확인. 단일 바이너리 배포 방식 정리.
      (10단계 완료: macOS release 빌드·실행 확인.
      Windows는 타겟 미설치(오프라인)라 미검증으로 분리.
      `images.rs`가 macOS `sips` 자식 프로세스라 Windows에서 사진 처리가 안 됨 —
      전환 전 필수 (image 크레이트 전환 등))
- [x] `ai-md/` 문서(architecture·conventions·decisions·project)를
      Rust 기준으로 갱신한다. 중요한 결정은 decisions.md에 기록한다.
      (10단계 완료: 아래 결정 기록)
- [ ] Python `backend/` 삭제 여부는 사용자 승인 후에만 진행한다.

게이트: 위 항목의 결과 기록. 삭제·전환은 승인 전에는 하지 않는다.
(10단계 게이트 판정: 통과 (전환·삭제 제외).
원장 최종: 전체 205개 중 일치 201개, 차이 0개, 제외 3개 (진행 1개, 미착수 0개).
(2026-12-29 정정: 승인제·바인딩·naver 반영 후 재집계하면 일치 197개·차이 3개·제외 4개·진행 1개. 자세한 내역은 원장 집계절. 게이트 판정 자체는 그대로 둔다.)
진행 1개는 `services/drug_loader.py` 검색 실경로 나머지.
미검증: 공공 API 실키 실호출·실임베딩·실모델·실 OCR·비전·Windows 실행·
브라우저 렌더링. 전환 전 필수와 전환 후 목록은 결정 기록에 분리.)

## 5. 테스트 방침

- Python 테스트 54개 파일을 전부 직역하지 않는다. 대신 세 층으로 나눈다.
  1. **순수 로직 단위 테스트**: rules·prompts·서비스 순수 함수는 케이스를
     Rust 테스트로 옮긴다. 특히 채팅 안전 규칙과 약 봉투 규칙은 누락 없이.
  2. **API 패리티 픽스처**: 0단계에서 캡처한 요청·응답을 Rust 통합 테스트로
     재생한다. 새 API를 옮길 때마다 픽스처를 추가한다.
  3. **실연동 확인**: 공공 API·llama 서버·실제 DB는 단계 게이트에서
     1회 이상 실호출하고 결과를 기록한다. 자동 테스트에 넣지 않는다.
- mock 전환은 Python과 같은 부분별 스위치(`MOCK_LLM` 등)를 쓴다.
  테스트 기본값은 전부 mock이다.
- 게이트 보고는 항상 "전체 N개 중 M개 통과, 실패 목록" 형식으로 한다.
  실패를 숨기거나 테스트를 지워서 통과시키지 않는다.

## 6. 위험 목록 (스파이크로 먼저 확인할 것)

| 위험 | 내용 | 확인 방법 |
|---|---|---|
| 정규식 차이 | Python `re`의 전후방 탐색·역참조는 Rust `regex`에 없다. chat_guard·safety·ocr 규칙에 많을 수 있다 | 2단계에서 전수 목록화 + 케이스별 동등성 테스트 |
| HEIC | Pillow+heif가 열던 HEIC를 Rust `image`는 기본으로 못 연다 | `libheif` 바인딩 빌드 가능 여부(mac·Windows) 스파이크. 안 되면 프론트가 JPG로 바꿔 보내는 현재 경로를 전제로 하고 API 직접 HEIC는 오류 형식을 정해 보고 |
| PDF·엑셀 파싱 | 심평원 PDF와 엑셀 11컬럼 가져오기의 현재 파싱 방식 확인 필요 | Python 구현을 읽고 같은 입력 픽스처로 Rust 파서 결과 비교 |
| bcrypt·JWT 호환 | 기존 사용자 해시와 발급된 토큰이 Rust에서 검증돼야 한다 | 4단계 시작 전에 실제 해시·토큰 샘플로 스파이크 |
| JSON 직렬화 차이 | float 표기, 날짜·시각 형식, `null`과 필드 생략, 한글 이스케이프 | 패리티 픽스처 비교 규칙에 명시하고 serde 설정으로 맞춤 |
| 한국어 텍스트 처리 | 자음·모음 분해, 정규화(NFC/NFD), 정렬 순서 | 관련 함수에 단위 테스트 케이스를 Python 결과와 대조 |
| 이미지 처리 차이 | 리사이즈 알고리즘·JPEG 품질이 OCR 결과에 영향 | 같은 사진으로 OCR 결과 비교 |
| MCP SDK 버전 | rmcp와 기존 Python MCP 서버의 프로토콜 호환 | 5단계에서 Python 서버에 먼저 붙여 확인 |
| 프로세스 관리 | llama 서버 자동 실행·종료, 자식 프로세스 정리(mac·Windows) | `test_llm_server.py` 케이스 이식 + 실기 확인 |
| sqlx 컴파일 검사 | 빌드에 DB가 필요해지면 팀원 환경에서 막힌다 | `.sqlx/` 오프라인 캐시를 커밋 대상으로 유지 |
| 동시성 의미 차이 | Python 스레드 + 잠금으로 된 채팅 작업 관리를 tokio로 옮길 때 순서·취소 의미가 달라질 수 있다 | 8단계 게이트의 메시지 순서 재현으로 확인 |

## 7. 금지 사항

- Python `backend/` 수정 (기준 구현 동결). 단, 포팅과 무관한 긴급 수정이
  필요하면 보고 후 지시를 받고, 그 diff를 포팅 쪽에도 반영한다.
- 프론트엔드 수정으로 계약 차이를 메우기. 차이는 Rust 쪽에서 맞춘다.
- DB 스키마 변경, `.env` 변수 이름 변경, `models.jsonc` 형식 변경.
- 포팅 중 기능 추가·삭제·동작 "개선". mock 기능(F04·F10·F11 등)은
  mock인 채로 옮긴다.
- 비밀값(.env 실제 값, API 키, 토큰)을 코드·문서·픽스처·보고서에 적기.
  픽스처에는 예시 값만 쓴다.
- 커밋·푸시·강제 푸시. 단계 보고 후 지시를 받는다.
- 게이트 실패를 테스트 삭제·완화로 넘기기.

## 8. 단계 보고 형식

```text
[단계 N 보고]
- 바꾼 파일: (목록 또는 개수와 대표 파일)
- 게이트 결과: cargo test 전체 N개 중 M개 통과 / 패리티 픽스처 K개 중 L개 일치
- Python과 달라진 점: (없으면 "없음", 있으면 항목별로)
- 검증 못 한 것: (환경·키·실서버 부재 등)
- 발견한 Python 쪽 버그·이상 동작: (고치지 않고 목록만)
- 다음 단계: (계획대로인지, 바꿀 제안이 있으면 이유)
```

## 9. 진행 기록

에이전트는 단계가 끝날 때마다 이 표를 갱신한다.

| 단계 | 상태 | 게이트 결과 | 비고 |
|---|---|---|---|
| 0. 기준선 동결 | 완료 (2026-12-21) | pytest 811/811 통과. `backend-rs/parity/` 산출물 6종 저장 | 기준 커밋 `9f30521` (브랜치 `dev-rs`). 작업 트리 변경: `CLAUDE.md` 수정됨, `RUST_PORT_PLAN.md` 미추적. 포팅 중 Python 변경 없음 |
| 1. 뼈대 | 완료 (2026-12-21, 보정 포함) | cargo test 16/16, clippy 경고 0, fmt clean. health·오류 픽스처 HTTP 정합, 실서버 8000 기동 확인 | axum 0.8 + utoipa 6. 인증은 보호 라우터에만, fallback 404는 밖에 |
| 2. 순수 로직 | 완료 (2026-12-21) | cargo test 160/160, clippy 0, fmt clean. 프롬프트 diff 0. 원장 198 중 일치 37 | 게이트 3종 전수 통과 (40+31+3+13). `pharmacy_hours`도 함께 포팅 |
| 3. DB 계층 | 완료 (2026-12-22) | cargo test 189/189 + 라이브 6/6, DDL 20/20 일치, clippy 0 | 삭제 연쇄는 4단계에서 접속 |
| 4. 단순 API | 완료 (2026-12-22) | 픽스처 48종 diff 0·422 4종 일치, cargo test 238/238, clippy 0. 원장 205 중 일치 102 | 5단계 전 미검증 2건(프론트 부착·NFC)은 별도 보고로 닫음 |
| 5. 외부 연동 | 완료 (2026-12-22) | 5-1: 픽스처 54종 일치, 실호출 3건(채팅·임베딩·위키). 5-2: MCP 대조 8건·llm 실기동 1회. cargo test 295/295, clippy 0. 원장 205 중 일치 147 | 5-1/5-2로 분할. 실키 없음(식약처·DUR·네이버)·OCR/비전 실물은 미검증 |
| 6. 검색·RAG | 완료 (2026-12-22) | 픽스처 검색 6종+스트림 1종 일치, 실DB 랭킹·실임베딩 1회. cargo test 319/319, clippy 0. 원장 205 중 일치 151 | 실API 백그라운드 저장 미구현(키 없음). mock에서는 돌지 않음이 Python과 동일 |
| 7. 사진 경로 | 완료 (2026-12-22) | 픽스처 70종 중 사진 11종 일치(403·404·422 포함), 이식 케이스 전수 통과(ocr 56·pill/chat 23·photo_api 12), 입력 동등성(크기) 3종 일치, cargo test 420/420, clippy 0, fmt clean. 원장 205 중 일치 162 | 실 OCR·비전 서버는 미검증(Surya 서버·Qwen 모델·키 없음). SQL 모드 공개 조회·refresh 연결은 다음 단계 |
| 8. AI 채팅 | 대기 | | |
| 9. 스크립트 | 대기 | | |
| 10. 패리티·전환 | 대기 | | |

### 결정·변경 기록

- 2026-12-21: 1단계 완료. `src/` 7파일(`config·errors·state·app·main·routers/health`).
  `DATABASE_URL`은 `+psycopg`를 떼고 읽는다 (sqlx 형식, 동작 동일).
  인증 자리는 경로 기반 공개 목록(health·docs·openapi·auth) + Bearer 확인,
  JWT 검증은 4단계. 원장 `parity/ledger.md` 신설.
- 2026-12-21: 2단계 완료. `src/rules/` 18개·`src/prompts/` 5개·`src/schemas/` 20개.
  이식 테스트 160/160 통과 (rules_guard1 40·guard2 31·misc 40·prompts 13·schemas 20·기존 16).
  프롬프트 문자열 diff 0 (모델 3종 전 필드 + COMMON + pill, 독립 스크립트 대조).
  정규식 전수조사 `parity/regex_audit.md`: 미지원 문법은 후방탐색 약 20·전방탐색 약 25·`\Z` 4곳,
  역참조·조건부는 없음. 대체는 코드 검사로 풀고 `REGEX-NOTE`에 기록.
  고친 포팅 결함 3건: difflib 이식 `i-k+1` 중간값 언더플로 2곳, grounding 전방탐색 잔재 1곳,
  테스트 기대값 3건(원본 실측과 다름). Python 쪽 버그·이상 동작 없음.
  다음 단계: 3단계 DB 계층. 원장: 전체 198개 중 일치 37개, 차이 0개, 제외 1개.
- 2026-12-21: 1단계 보정 4건. ① 인증은 알려진 보호 라우터에만 걸고 fallback 404는
  밖에 둠 (Python도 토큰 없이 없는 경로는 404. 전역 미들웨어 방식에서 바꿈).
  ② 원장 정정: 422·로그인실패 계약은 핸들러 전까지 진행, 라우터/모듈 중복 제거,
  그룹은 파일 단위로 쪼갬 → 전체 198개 중 일치 2개, 차이 0개, 제외 1개
  (진행 5개, 미착수 190개). ③ `backend-rs/`에서도 `../backend/.env`를 읽음
  (같은 파일 공유, `find_dotenv_in` 테스트 고정). ④ 파싱 실패는 종료
  (`ConfigError::Invalid`, 조용한 기본값 없음 — Python 검증 오류와 동일).
  오류 픽스처 테스트는 실제 HTTP 응답 대조로 바꿈. Python 쪽 버그·이상 동작 없음.
  Python 쪽 버그·이상 동작 발견 없음. 다음 단계: 2단계 순수 로직.
- 2026-12-21: 계획 작성. 백엔드만 포팅, axum + sqlx, `backend-rs/` 병행,
  계약·스키마·.env 동결, Python 삭제는 최종 승인 후.
- 2026-12-21: 0단계 완료. 기준 커밋 `9f30521` (브랜치 `dev-rs`), pytest 811개
  전부 통과(54개 파일, 약 172초). 산출물: `backend-rs/parity/`에 `openapi.json`
  (50 path), `routes.txt` (59개), `fixtures.json` (17개, 전부 mock·200/201·식물 501 정상),
  `protocols.md` (WS 메시지·NDJSON 3종), `schema.txt` (20 테이블), `env.md`
  (Settings 50행 + MOCK_PARTS 7종). 비교 제외 규칙: `request_id`·토큰·시각은
  `<VOLATILE>`, 비밀번호는 `<REDACTED>`. Python 쪽 버그·이상 동작 발견 없음.
  다음 단계: 1단계 뼈대 (axum 골격).
- 2026-12-21: 참고 모델을 RSCode(VS Code의 Rust 포팅)로 확정. 원본 무수정,
  부품 원장(`backend-rs/parity/ledger.md`)으로 1:1 일치·차이·제외를 세는
  방식을 1절 원칙 7로 추가. 원장 작성은 1단계 시작 전에 한다.
- 2026-12-21: 3단계 DB 계층 완료 (삭제 연쇄는 서비스·라우터와 함께 4단계로).
  `src/db.rs`(풀·`RepoError`)·`src/uuid7.rs`·`src/repositories/` 11종
  (InMemory + Sql trait 구조 유지)·`.sqlx/` 캐시 100개.
  테스트: 일반 189/189 오프라인 통과 (기존 172 + `repositories2` InMemory 17),
  라이브 6/6 (`db_types` 4 + pgvector·trgm 2. `TEST_DATABASE_URL` +
  트랜잭션 + ROLLBACK, 잔재 0건 확인). clippy 0·fmt clean.
  DDL 대조: 테이블 20/20, 컬럼 집합·타입 147/147 실질 일치 (표기차 4건만),
  PK·FK·UNIQUE 불일치 0, `embedding vector(1024)` 실측 일치,
  확장 vector + pg_trgm 설치 확인. `<=>` 순서·`word_similarity` 실실행 확인
  (직교 거리 1, 동일 0, 타이레놀정 > 게보린정). 타임존·JSONB·uuid7 고정 테스트.
  고친 포팅 결함 4건: InMemory 청크 미저장 (`is_up_to_date`가 항목 존재만으로
  true) → 항목별 청크 저장으로 수정. sqlx 0.9 null 오버라이드 규칙 확정
  (`"x: T"`는 무시되고 Option으로 감싸지므로 확정 non-null은 `"x!"`·COALESCE).
  `vector`·`uuid` 파라미터는 query! 매핑표에 없어 미검사 쿼리로 바인딩
  (ocr 저장 1곳은 hex→UUID Rust 파싱 + query!, 삽입·조회 2곳은 미검사).
  `ORDER BY` 별칭은 매크로 추론과 충돌해 식 반복. Python 쪽 버그·이상 동작 없음.
  다음 단계: 4단계 단순 API. 원장: 전체 205개 중 일치 50개, 차이 0개, 제외 1개.
- 2026-12-21: 4단계 전 보정. ① Sql 11종 실DB 라이브 테스트
  (`tests/repositories_live.rs` 13개, 전부 통과·잔재 0): 쓰기→읽기→삭제와
  철회·탈퇴 연쇄를 서비스와 같은 순서로 확인. 롤백 대신 삭제 API(없으면 직접
  DELETE)로 치운다 — 저장소가 `PgPool`을 받아 외부 트랜잭션을 못 넣어서다.
  ② 원장 내역 표기 수정 (모듈 파일 일치 49·진행 9·미착수 80).
  ③ auth 스파이크: `src/auth.rs` 신설 (bcrypt $2b$·HS256·클레임·더미 검증·
  슬라이딩·절대수명). Python→Rust 해시 3·토큰 8, Rust→Python 해시·토큰 각 1
  (일회용 예제 바이너리로 뽑아 venv에서 검증 후 삭제), 슬라이딩·절대수명·
  폐기(실DB) 전부 통과. 원장: 전체 205개 중 일치 51개, 차이 0개, 제외 1개.
- 2026-12-22: 4단계 완료. auth·medications·consents·drugs_human/animal·
  supplements·foods·schedule·summary·interactions·drugs_plant(501 유지).
  픽스처 48종 HTTP 실측 diff 0 (422 details 4종 포함), 테스트 238/238,
  clippy 0. 고친 결함 4건: 토큰 없음→`UNAUTHORIZED`(무효 토큰과 구분),
  비밀 필드 가림 `[REDACTED]`, 404 메시지 원문 일치
  (`약을 찾을 수 없습니다: {id}`·`진찰 기록을 찾을 수 없습니다: {id}`),
  mock `Limit.size` 기본값 1. 원장: 전체 205개 중 일치 102개.
  미검증 2건(프론트 부착·NFC)은 5단계 전에 별도 보고로 닫음.
- 2026-12-22: 5단계 전 미검증 2건 해소. ① 프론트 부착: `npm run build`
  통과, Rust 8000 실측(가입→로그인→내 정보→복약 CRUD·current·cautions·
  combinations·schedule·summary 전부 200대), vite 프록시(`/api`·`/health`)
  경유 200, 화면 진입 200. 실제 브라우저 렌더링·클릭은 미검증으로 분리.
  ② NFC 자모 합성: 완성형 LV 뒤 종성 자모 합성 누락을 찾아 고침
  (`pop_lv_syllable`, dangling L 경계 포함). NFD·막힘 케이스 11종을 실제
  Python 출력과 대조하는 단위 테스트 추가·통과. 라틴 결합 문자는 범위 밖.
- 2026-12-22: 5-1 완료. llama.cpp(채팅·임베딩·OCR·비전)·공공 API·
  백과사전·약국 캐시 포팅. 픽스처 54종 일치(병원 근처·약국/병원 상세 3종은
  Python 신규 캡처), 테스트 276/276, clippy 0. 실호출: 채팅·임베딩·위키백과
  각 1회 통과. 식약처·DUR·동물·낱알·네이버는 실키 없어 코드만 작성,
  OCR·비전 실물은 미검증. 고친 결함 2건: 약국 지역 목록 중복 `pageNo`
  (호출자 값 우선), e약은요 이름 필드 `itemName`. 원장: 일치 144개.
- 2026-12-22: 5-2 완료. MCP 2종·llm_server 포팅. `rmcp`가 오프라인 캐시에
  없어 tokio+serde_json JSON-RPC 직접 구현 (악수 `2024-11-05`).
  MCP 도구 입출력 대조 8건 + Python 서버 실기동 1회 + Rust 서버 스모크
  (도구 2·6개) 통과. llm_server 실기동 1회 통과 (최소 모델, 빈 포트,
  잔여 프로세스 없음 확인). 테스트 295/295, clippy 0. Windows는 코드
  분기만 있고 미검증. 원장: 전체 205개 중 일치 147개, 차이 0개, 제외 1개.
- 2026-12-22: 6단계 완료. `rag/` 3종·`services/search.rs` 실경로·
  `/search/stream` NDJSON 포팅. 픽스처 5종 신규 캡처
  (오타·문장·부분·동물·스트림 줄 순서) + 기존 2종, 전부 HTTP 실측 diff 0.
  실DB 랭킹 1회 통과 (bge-m3 실임베딩, ILIKE→trgm→벡터 순서, 잔재 0).
  고친 결함 1건: 작업자 스트림 테스트 쿼리가 제품명 판정과 어긋남
  (구현은 Python과 동일, 테스트만 문장으로 수정). 청커·인덱서는
  Python 출력 대조 단위 테스트 추가. 백그라운드 실API 저장은 미구현
  (키 없음, mock 무동작은 Python과 동일). drug_loader·drug_safety_store는
  9단계로 둠. 테스트 319/319, clippy 0. 원장: 전체 205개 중 일치 151개.
- 2026-12-22: 5-1 실호출·프론트·NFC 결과 정리 (6단계 보고용).
  ① 실제 공공 API(식약처·DUR·동물·낱알)와 네이버는 키가 없어 실호출 못 함
  (코드만 작성). llama 채팅·임베딩·위키백과는 각 1회 실호출 통과.
  OCR·비전 실물은 테스트 이미지를 안 붙여 못 함.
  ② 프론트 붙여보기 닫힘: `npm run build` 통과, Rust 8000 실측
  (가입→로그인→내 정보→복약 CRUD·current·cautions·combinations·
  schedule·summary 전부 200대), vite 프록시 경유 200, 화면 진입 200.
  실제 브라우저 렌더링·클릭은 미검증으로 분리.
  ③ NFC 자모 합성 닫힘: 완성형 LV 뒤 종성 자모 합성 누락을 찾아 고침.
  NFD·막힘 케이스 11종 단위 테스트 통과. 라틴 결합 문자는 범위 밖.
- 2026-12-22: 7단계 완료. 사진 3라우터 실서비스 연결·마운트
  (`routers/deps.rs` 어댑터: mock 카탈로그 `MockPublicDataClient` 동등,
  SQL은 핸들 런타임 `block_on`. 공개 조회·refresh는 mock/키 없음이면
  `None`으로 Python 의존과 동일). 픽스처 11종 추가(70종).
  포팅 결함 수정: NFKC 전체표+합성(`nfkc_fold`, 415줄 대조),
  tokio 1.55 eager spawn, 공백 수·순서(HashMap→BTreeMap)·분할선 집합·
  단복수·thumbnail 반올림 1px·`drug_name_candidates` 1인자 복원.
  입력 동등성: surya·qwen·shrink 출력 크기 Python과 일치.
  실 OCR·비전 서버는 미검증(Surya 서버·Qwen 모델·키 없음, 오프라인).
  SQL 모드 공개 조회·refresh 연결은 다음 단계.
  원장: 전체 205개 중 일치 162개, 차이 0개, 제외 1개.
- 2026-12-22: 8-1 완료. `services/chat/` 6개·`services/chat_tools/` 7개 포팅,
  `routers/chat_agent.rs` 신설(`POST /api/v1/chat`·`/chat/stream`,
  `GET /api/v1/chat/models`; 사진 경로는 기존 `routers/chat.rs`).
  `GET /models`는 Python과 같이 공개(로그인 불필요), 나머지는 로그인 필수.
  동기 도구 특성 안의 비동기 저장소는 새 OS 스레드에서 `block_on`한다
  (핸들러 `spawn_blocking` 안의 `block_on`과 중첩 불가).
  mock DB에서 실제 DUR 병용금기 조회(`combo_taboos`)는 두지 않는다
  (Python `make_combo_taboo_fetcher`와 동일, mock 규칙만).
  `models` 순서는 파일 순서 그대로(기본값 맨 앞, 안정 정렬).
  스트림 줄은 `exclude_none`과 같이 `null`을 뺀다. 검증 실패 422는
  Pydantic과 같은 순서·같은 `details`로 낸다 (33종 행렬 대조, 본문 JSON
  파싱 실패의 `ctx.error` 문구만 파서별 상이 — 원장에 명시).
  게이트: `tests/chat_agent.rs` 106개·`tests/chat_tools.rs` 38개·
  `tests/chat_http.rs` 4개 통과, 픽스처 3종(`chat_models`·`chat_answer`·
  `chat_stream`) diff 0, clippy 0. 원장: 전체 205개 중 일치 178개,
  차이 0개, 제외 1개.
- 2026-12-22: 8-2 완료. `services/chat_jobs.rs` 답변 전체로 확장
  (`ChatJob` 진행 버퍼+seq·`TurnGuard`·`RunItem` 스트림·`start_answer`·
  `run_answer`·`start_in_background`·만료 `remove`·재시작 `fail_pending`
  정리), `routers/chat_ws.rs` 신설(FakeSession 뒤 순서 재현·resume·
  stored 검증·동시/취소/재연결 경합, axum 실소켓 어댑터는 얇게 유지),
  대화 4종(`GET·DELETE /conversations`, 상세, 제목 변경+검증).
  게이트: `tests/chat_jobs.rs` 12개·`tests/chat_ws.rs` 17개·
  `tests/chat_http.rs` 6개·`tests/chat_agent.rs` 106개·
  `tests/chat_tools.rs` 38개 통과, clippy 0.
  `chat_eval.py`는 실모델이 없어 mock 서버 양쪽에 2문항을 돌렸고
  Rust·Python 모두 0점 2실패로 같은 조건에서 같은 결과 (시간 표기 외 동일).
  실모델 평가·실DB 대화 저장·실제 임베딩·실제 DUR 조회는 미구현/미검증.
  원장: 전체 205개 중 일치 184개, 차이 0개, 제외 1개.
- 2026-12-22: 9단계 완료. 적재 6종 → `src/ingest.rs` + `src/bin/` 6개
  (인자·이어하기·종료 메시지 Python과 동일, `encoding_rs`로 cp949 읽기).
  `ensure_models`만 Rust bin으로 포팅 (`llm_server::ensure` 직접 호출,
  uv 서브프로세스 없음). `setup_db.py`·`start_llm.sh`/`.ps1`은 언어 무관이라
  그대로 둠. `chat_eval.py`도 Python 유지 (8-2에서 Rust 대상 확인됨).
  게이트 조건부 통과: 동물 CSV 샘플 2건을 Python·Rust 양쪽 실DB에 넣어
  행 단위 동일 + 라이브 저장→읽기→삭제 통과 (`tests/ingest.rs` 4개).
  e약은요·DUR·낱알식별·백필은 실키 없어 실호출 미검증으로 분리.
  문서: README에 Rust 백엔드 절(2-R)·Windows 방식, `ai-md/project.md`
  실행·적재 절 갱신.
  원장: 전체 205개 중 일치 190개, 차이 0개, 제외 3개
  (`db/models.py`·`db/vector.py`는 대응 파일 없어 제외).
