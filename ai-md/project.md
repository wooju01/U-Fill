# 프로젝트 개요

**U-Fill** — 복약 정보 서비스. 사람 약·동물용 약·건강기능식품 정보를 찾아 보여주고, 복용 중인 약의 조합 경고와 하루 일정을 정리한다.
모든 화면과 응답에 "의학적 조언이 아닌 정보 제공" 안내를 넣는다.

## 현재 단계: 뼈대 (mock) + 실DB 저장

- 외부 연동(AI·OCR·공공데이터)은 mock 데이터를 돌려준다 (`USE_MOCK=true`).
- 저장소(사용자·복약·세션폐기·OCR기록)는 PostgreSQL을 쓴다 (`USE_MOCK_DB=false`, `alembic upgrade head`).
- 약 카탈로그는 mock 시드 8종(0006)으로 채워져 있고, 공공데이터 연동 때 교체한다.

## 기술 스택

- Backend: Python 3.12 (`.python-version` + uv가 버전·패키지 관리, `uv sync` 한 번이면 준비 끝), FastAPI, Pydantic v2, pydantic-settings
- DB: PostgreSQL 18 + pgvector 0.8.7 (네이티브 우선, 없으면 `docker compose up -d`로 pgvector 이미지 사용. 팀 전체 18로 통일), SQLAlchemy 2.x, psycopg 3, Alembic
- Frontend: React (Vite, **JavaScript — TypeScript 안 씀**), Tailwind CSS v4 (`@tailwindcss/vite`, `tailwind.config.js` 없음)
- AI: llama.cpp `llama-server` (OpenAI 호환). 채팅 MedGemma 4B, 임베딩 bge-m3 — 포트 분리. OCR PaddleOCR

## 기능 목록

| 번호 | 기능 | API | 상태 |
|---|---|---|---|
| F01 | 개인 복약 정보 등록·조회 | `GET/POST /api/v1/medications`, `POST /api/v1/medications/import` (편집 행 JSON 저장, 11컬럼 해시 중복 방지) | 로그인 필수 (사용자별 분리) |
| F02 | 사람 약 정보 (e약은요) | `GET /api/v1/drugs/human[/{id}]` | mock |
| F03 | 동물용 약 정보 | `GET /api/v1/drugs/animal[/{id}]` | mock |
| F04 | 건강기능식품 정보 | `GET /api/v1/supplements[/{id}]` | mock |
| F05 | 약 봉투 사진 분석 (OCR) | `POST /api/v1/ocr/envelope` | mock |
| F06 | 임베딩 기반 통합 검색 (RAG) | `GET /api/v1/search` | mock |
| F07 | (비어 있음 — 채팅 기능 예정) | - | 예정 |
| F08 | 병용금기 경고 (DUR) | `POST /api/v1/interactions` | mock |
| F09 | 효능군 중복 경고 (DUR) | `POST /api/v1/interactions` (같은 응답) | mock |
| F10 | 약·음식 주의 정보 | `GET /api/v1/foods?drug_id=` | mock |
| F11 | 하루 복용 일정 정리 | `POST /api/v1/schedule` | mock |
| F12 | 복용 상태 2~3줄 요약 | `GET /api/v1/summary` | 로그인 필수 (사용자별 분리) |
| 확장 | 식물용 약 정보 | `GET /api/v1/drugs/plant` | 비활성 (501) |
| 인증 | 회원가입·로그인·내 정보·로그아웃 | `POST /api/v1/auth/signup`·`POST /api/v1/auth/login`, `GET /api/v1/auth/me`·`POST /api/v1/auth/logout` | 메모리 저장 (JWT, 세션별 폐기) |

## 실행

- Backend: `cd backend && uv run uvicorn app.main:app --reload` → http://localhost:8000/docs (최초 1회는 `uv sync`, DB 테이블은 `uv run alembic upgrade head`)
- Frontend: `cd frontend && npm run dev` → http://localhost:5173 (`/api`는 백엔드로 프록시)
- 테스트: `cd backend && python -m pytest -q` (DB 없이 동작)
