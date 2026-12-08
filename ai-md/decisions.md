# 결정 기록

새 결정은 맨 위에 추가한다. 형식: 날짜 — 결정 / 이유

- **2026-12-08** — AI 채팅(F07)을 도구를 고르는 에이전트로 바꿈. 도구: 약 정보 검색(없으면 웹 검색), 내 복약 목록(F01), 같이 먹어도 되는지(F08·F09 규칙), 음식 주의(F10), 없음(잡담). 한 질문에 도구 하나. 도구 고르기는 **키워드 규칙이 먼저**, 안 걸리면 MedGemma가 JSON 스키마(`response_format`)로 고름. 고른 도구가 못 찾으면 약 정보 검색으로 한 번 더. 임베딩을 도구 고르기 전에 해서 모델 교체를 질문당 한 번으로 줄임. 답변에 "괜찮다·안전하다" 단정이 있으면 규칙이 주의 문장을 붙임 / 딱딱한 고정 답변 대신 대화형으로. MedGemma 4B는 실측에서 도구를 잘못 고르고(와파린 질문 → 내 약 목록) 그 결과로 틀린 내용을 지어냈고, "괜찮습니다" 단정 지시를 어겨서 확실한 부분은 규칙에 맡김.
- **2026-12-08** — AI 채팅 웹 검색은 MCP로 DuckDuckGo(`uvx duckduckgo-mcp-server`)를 붙인다. 우리 약 데이터에 근거가 0건일 때만 쓰고, 웹 답변은 "확인되지 않은 정보" 안내·링크를 붙이며 숫자(용량·횟수·나이)를 하나도 허용하지 않는다. 검색 실패·봇 차단(결과 0건)은 오류 없이 "찾지 못함" 안내로 넘어간다. 차단 우회(브라우저 흉내)는 쓰지 않는다. `USE_MOCK_WEB`으로 따로 켠다 / 팀 결정(DuckDuckGo + MCP). 일부 네트워크에서는 DuckDuckGo가 봇 차단(HTTP 202)을 해서 결과가 0건일 수 있음 — 계속 막히면 Brave·Tavily 등으로 교체 검토.
- **2026-12-08** — AI 채팅(F07)은 근거 기반으로만 답한다: ① 응급 표현은 규칙이 감지해 119 안내(AI 호출 안 함) ② 근거 검색 0건이면 AI 호출 안 함 ③ AI 답변에 근거에 없는 숫자(용량·횟수·나이)가 있으면 규칙이 답변을 막음. 대화 기록은 서버에 저장하지 않고 클라이언트가 매번 보냄(최대 20개). 검색은 최근 사용자 질문 3개를 합쳐서 함 / MedGemma 4B가 지시문을 어기고 근거 없는 복용 횟수·나이를 지어내는 것을 실측으로 확인함.
- **2026-12-08** — `USE_MOCK_LLM` 추가: LLM·임베딩만 실제 llama.cpp로 켤 수 있음(비우면 `USE_MOCK`을 따름) / 공공데이터·OCR 실제 구현 전에도 AI를 시험하기 위해.
- **2026-12-08** — LLM 서버는 llama.cpp `llama-server` **라우터 모드 하나, 포트 하나**로 띄우고 모델은 한 번에 하나만 올린다(`--models-max 1`). 요청의 `model` 값에 따라 bge-m3(임베딩) ↔ MedGemma 4B(채팅)를 교체하며 차례대로 처리한다 / 포트·메모리를 아낌. 대신 질문마다 모델 교체 시간(수 초)이 생김 — 느리면 `--models-max 2`로 바꿔 둘 다 올려 둘 수 있음.
- **2026-12-08** — 패키지 관리는 uv로 통일 (`backend/pyproject.toml` + `uv.lock`, `requirements.txt` 삭제). `uv sync` 한 번이면 Python 3.12 가상환경·패키지가 준비됨 / activate·pip·버전 수동 관리가 필요 없음.
- **2026-12-08** — DB Docker 사용을 허용한다 (네이티브 우선, 없으면 루트의 `docker-compose.yml`로 `pgvector/pgvector:pg18` 사용). 아래 "Docker를 쓰지 않는다" 결정은 폐기 / 네이티브가 없는 PC(특히 Windows)에서는 pgvector 직접 빌드보다 이미지가 확실함.

- **2026-12-08** — 팀 전체 로컬 DB를 PostgreSQL 18 + pgvector 0.8.7로 통일 (macOS: Homebrew, Windows: EDB 설치 + pgvector 소스 빌드). / 최신 안정 버전. 19는 19.0 첫 릴리스라 보류, 17은 Homebrew pgvector 미지원.
- **2026-12-08** — 백엔드 `api/routes/` → `routers/`, `api/deps.py` → `dependencies.py`로 옮기고 `repositories/` 계층 추가. 프론트엔드는 `constants/ hooks/ layouts/ router/ styles/ components/{common,drug}`로 세분화. / 폴더 역할을 분명히 해서 여러 명이 나눠 작업하기 쉽게.
- **2026-12-08** — 광고 문구 규칙 검사(F07) 삭제. F07 번호는 비워 두고 채팅 기능에 쓸 예정 (채팅은 아직 만들지 않음).
- **2026-12-08** — (폐기, 위 결정으로 변경) Docker를 쓰지 않는다. PostgreSQL + pgvector는 로컬에 설치한다.
- **2026-12-08** — 서비스 이름은 U-Fill (초기 명세의 "Medic AI" 대신). DB 사용자·DB 이름도 `medic`/`medic_ai` → `ufill`/`ufill`.
- **2026-12-08** — 지금 단계는 뼈대만: 모든 기능 mock, 실제 AI·OCR·공공 API 호출 없음.
- **2026-12-08** — DB 종류 값(kind, section_type, rule_type, status)은 PostgreSQL ENUM 대신 VARCHAR + CHECK. / 값 추가가 쉬움.
