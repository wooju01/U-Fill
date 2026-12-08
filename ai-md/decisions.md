# 결정 기록

새 결정은 맨 위에 추가한다. 형식: 날짜 — 결정 / 이유

- **2026-12-08** — DUR 품목정보 API를 두 번째 약 정보 출처로 추가. 품목기준코드로 e약은요와 합치고, e약은요를 기본으로 DUR은 '주의사항'만 보탠다(e약은요가 없는 약은 DUR이 효능·주의사항·보관법을 채움). `drugs`에 `ingredients`·`efficacy_group`·`etc_otc` 컬럼 추가(0004). / e약은요는 일반의약품 위주 4,700건뿐이라 전문의약품이 검색되지 않았다. DUR에는 효능 문장이 없어 약효 분류·성분으로 대신한다.
- **2026-12-08** — httpx INFO 로그를 끈다. / 공공데이터 API는 요청 주소에 인증키가 들어가 로그에 키가 남았다.

- **2026-12-08** — 통합 검색은 제품명 일치(pg_trgm, 오타 허용)를 의미 검색보다 먼저 보여주고, DB에 없는 제품명은 검색할 때 e약은요 API에서 받아 온다. / 의미 검색만으로는 '타이레놀' 같은 제품명 검색이 엉뚱한 약을 보여줬고, 전체 적재가 끝나기 전에도 찾는 약을 볼 수 있게.
- **2026-12-08** — llama-server 주소(`LLM_BASE_URL`)는 `localhost` 대신 `127.0.0.1`. / Windows에서 localhost가 IPv6(::1)로 먼저 붙으려다 요청마다 약 2초씩 늦어졌다.
- **2026-12-08** — 임베딩 모델은 bge-m3 (GGUF Q8_0, 1024차원), llama.cpp로 실행 (라우터 프리셋 `bge-m3` 또는 임베딩 단독 서버). / 무료·로컬, 한국어 성능이 좋은 다국어 모델이고, 채팅 모델과 같은 llama.cpp로 운영할 수 있어서. Q8_0은 F16 대비 품질 차이가 거의 없고 크기가 절반. (구형 GPU GTX 750 Ti Vulkan은 CPU보다 느려 CPU로 실행)
- **2026-12-08** — `USE_MOCK` 하나 대신 부분별 전환(`MOCK_LLM`, `MOCK_EMBEDDING`, `MOCK_DRUG_DB`)을 둔다. 비우면 `USE_MOCK`을 따른다. / 약 검색만 먼저 실제로 붙이고 나머지는 mock으로 두기 위해.
- **2026-12-08** — e약은요 항목 매핑: 효능(efcyQesitm), 사용법(useMethodQesitm), 주의사항(atpnWarnQesitm+atpnQesitm), 상호작용(intrcQesitm), 부작용(seQesitm), 보관법(depositMethodQesitm). 청크는 문장 단위로 최대 500자.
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
