# 섀도 플래너 (0~1단계) — 복사본 작업 기록

원본 `backend/`는 건드리지 않고 `backend-shadow/`에만 구현했다.
본 결정에 영향을 주지 않으면서 플래너 후보의 action/query 일치율을 잰다.

## 게이트 0 판정 (측정 문서 기준)
- ① 배선: 통과. 운영 배선으로 플래너 입력=실제 결정 입력 동일, 결과는 버린다.
- ② hints: 불통과. `keyword_hints`는 12/11~14 리팩터 때 삭제됐고 main에도 없다 (모델 판단이 대체).
  현재 `hints`는 항상 `[]`라 `hint_conflict`는 항상 false다. 살리면 규칙 라우팅 변경이라
  금지 범위라서, 문서 게이트대로면 측정이 무효다. 결정 필요.
- ③ 별도 포트 8081: 환경 작업. 코드는 `PLANNER_BASE_URL`로 지원한다.
- ④ HMAC: 통과 (프로세스 임시 키, 재시작하면 해시 비교 불가·플래그로 견줌).
- ⑤ 기록: 측정 시점에 적는다. 섀도 복사본은 미커밋 작업 트리라 측정 전 커밋이 필요하다.

## 가정과 다른 점 (보고)
- `keyword_hints` 심볼은 없고 `hints`는 빈 리스트로 시작한다(위 게이트 0-②).
- 모델 교체(swap) 횟수를 셀 기존 신호는 없다. 요청마다 `chat_model_parts()`로 갈릴 뿐 카운터가 없어
  로그의 `model_swap`은 None이며 지표를 지어내지 않았다.

## 변경 파일 (원본 대비)
- `app/core/config.py`: `PLANNER_BASE_URL`(기본 ""→라우터), `PLANNER_MODEL`(기본 ""→기본 채팅 모델),
  `PLANNER_SHADOW_ENABLED`(기본 false) 추가. OCR_BASE_URL 패턴을 따르고 새 로딩 방식 없음.
- `app/providers/factory.py`: `make_planner_llm()` 추가. `LlamaCppLLM` 재사용, HTTP 클라이언트 신설 없음,
  think 예산 0(호출 쪽이 논씽크 스트림만 씀). 플래그 off·주소 없음이면 None.
- `app/services/chat/plan.py`: `_build_system()`·`_stream_plan_call(llm, system, turns, schema, think)` 분리.
  `decide()`는 `think=True`로 기존과 동일하게 동작. 검증·안전망 로직 무변경.
- 운영 배선 (측정 문서 게이트 0-①): `flow.py` 결정 지점·`multi.py` 약별 결정·`chat()`·라우터 3곳
  (`POST /chat`, `/chat/stream`, WS `ChatAnswerer._work`)에 `planner_llm`·`shadow_log_path`를 넘긴다.
  `planner_llm=None`이면 기존 `decide()` 경로 그대로라 응답·판정 무변경. `make_planner_llm`은
  플래그 off·주소 없음이면 None을 돌려준다. query 해시는 무염 sha256 → 프로세스 임시 키 HMAC으로 교체.
- `app/services/chat/planner_shadow.py` (신규): `decide_with_shadow()` — 기존 결정을 그대로 돌려주고
  확정 뒤에만 데몬 스레드로 플래너를 병행 호출. 결과는 버리고 카운터+JSONL 로그만 남긴다.
  실패·타임아웃·형식 오류는 삼키고 재시도 없음. 로그에 질문 원문·약 이름 없음
  (query는 해시 16자+일치 플래그만).
- `scripts/planner_shadow_report.py` (신규): 일치율·혼동표·query 일치율·지연 p50/p95·오류율. 빈 로그면 알림 후 종료.
- `tests/test_planner_shadow.py` (신규 5건): 일치·불일치·형식 오류·타임아웃·비활성화 동일성.
- `.env.example`: `PLANNER_*` 이름만 추가.

## 검증 결과
- 플래그 off 전체: 650건 통과 (기존 645 + 신규 5).
- chat_eval 40건 mock 서버 off/on: 건별 판정 동일 (off 11통과/29실패 ↔ on 11통과/29실패, 실패는 mock 답변의 한계로 동일).
- 결정 단위 40건 (반대 mock 플래너): 40/40 동일. mock 지연 plan 0.0ms / planner 0.0~0.1ms.
- 실측 (2026-12-17, 실 라우터 8080, medgemma2 상주): 플래너 1회 호출(think 0) 9298ms,
  action=search_our_drugs, query 정상, error 없음. 모델 로딩 없이 잰 순수 생성 지연.
- 미측정: 실제 모델 일치율 40건 분포 (전체 chat_eval 실측은 건당 수십 초×40건이라 별도 승인 후 실행).

## 되돌리는 법
- `PLANNER_SHADOW_ENABLED=false` (기본값) 또는 `.env`에서 `PLANNER_*` 세 줄 삭제.
- `decide()`·`flow.py`·`chat_guard`는 손대지 않아 플래그 off면 기존 경로와 바이트 단위로 동일하다.

## route 코드 결정 (2026-12-17, dev-agent fad6c52 기준 작업)
- judge 스키마에 drugs/my_drugs 추가, route 지시 삭제. `_route_from_drugs()`가 약 2개 이상 또는
  (내 약 + 약 1개 이상)일 때만 check_interactions. 모델 반환 route는 무시한다.
- 섀도우 테스트 657건 통과. score.py도 코드 결정 route로 견준다.
- Qwen3.5-2B no-think 재채점 exact 21/40, kanana 16/40, LFM2.5 13/40 (아래 최종 보고 참조).
