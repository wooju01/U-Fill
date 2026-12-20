# backend-tourney — 프롬프트 토너먼트·하네스 실험물 (원본 `backend/` 미변경)

`/tmp/u-fill-backend-exp` 작업물을 워크스페이스에 옮긴 복사본.
`backend-shadow/`(섀도 플래너, 다른 세션)와 같은 방식의 분리 실험 폴더.

## 구성
- `backend/` — 스트립 1단계 + 마크다운 벗기기 제거 + 하네스 토글(H_T1/H_T2/H_T3) 들어간 복사본. `.venv` 제외 (`uv sync`로 재생성). `.env` 비밀값은 비워둠 (실행 시 원본에서 복붙).
- `scripts/` — `chat_eval.py`(마크다운 감점 제거)·`chat_eval_cases.json`(off-topic 기대치 `뿐`으로 수정) 복사본.
- `models.jsonc` — 베이스라인 (변형은 실행 시점에 덮어씀. 원본 아님).
- `tourney_variants.json` — 프롬프트 11종 (v01~v11).
- `tourney30.json` — 상황 30개 + 변형 5종 (w1~w5, v06 베이스).
- `run_tournament.py` / `run_harness.py` / `run_w1.py` — 실행 러너.
- `eval-results/` — 점수 보고서.
- `STRIP_PLAN.md`·`strip1_*.md`·`research_notes.md` — 기록.

## 확정 결과 (medgemma2)
- 프롬프트 30상황: 1위 w4 (v06+증상우선+지어내기금지) 24/30. 원본 `models.jsonc`에 반영됨.
- 하네스 5종 (v06 고정, 7상황): h1/h2/h3 공동 6/7, h4/h5 4/7. 개요 키워드 복원(h4)이 오히려 multi-follow-up·off-topic을 깨뜨림. 하네스는 현 상태 유지.
- 통째질문 개요 정리(`overview-otc`)는 전 변형 실패 — 프롬프트로 안 되는 코드 경로 문제.

## 실행법 (복사본 기준)
- 라우터: `llama-server --models-preset scripts/llm-models.ini --models-max 1 --host 127.0.0.1 --port 8083` (8080·8081·8082는 사용 중이라 피함)
- 서버: `cd backend-tourney/backend && uv sync && uv run uvicorn app.main:app --port 8001` (LLM_BASE_URL을 8083으로)
- 토너먼트: `cd backend-tourney && TOURNEY_SPEC=tourney30.json python3 run_tournament.py --only=w4`
- 하네스: `LLM_BASE_URL=http://127.0.0.1:8083/v1 python3 run_harness.py --only=h1`
