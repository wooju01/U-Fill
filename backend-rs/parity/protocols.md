# 실시간 계약 동결본 (2026-12-21, 기준 커밋 `9f30521`, 브랜치 `dev-rs`)

출처는 코드 주석이 아니라 코드 본문이다. Rust 포팅은 이 문서와 같게 동작해야 한다.

## WebSocket `WS /api/v1/chat/ws` (`backend/app/routers/chat.py`)

- 전역 로그인 확인(main.py) 밖에 있는 별도 라우터(`ws_router`). 첫 메시지로 토큰 확인.
- 연결 뒤 토큰 대기 10초(`WS_AUTH_TIMEOUT`), 무진행 시 15초마다 서버→`ping`(`WS_PING_SECONDS`).
- 로그인 실패 종료 코드: 4401(`WS_CLOSE_UNAUTHORIZED`).

화면 → 서버:

| 메시지 | 내용 |
|---|---|
| `{"type":"auth","token"}` | 처음 한 번. 아니면 종료. |
| `{"type":"ask", ChatAsk}` | `conversation_id`, `content`, `drug_names`, `model` |
| `{"type":"resume", ChatResume}` | `message_id`, `from_seq` (받은 순번부터 이어받기) |
| `{"type":"ping"}` | 서버가 `{"type":"pong"}` 으로 답함 |

서버 → 화면:

| 메시지 | 내용 |
|---|---|
| `{"type":"ready"}` | 인증 직후 한 번 |
| `{"type":"started","conversation_id","message_id"}` | 질문 접수 직후 |
| `ChatEvent + {"message_id","seq"}` | 진행 상황. `seq`는 0부터 증가 |
| `{"type":"stored","message"}` | 작업이 메모리에서 사라졌으면(10분 경과·재시작) 대화 기록의 답 |
| `{"type":"error","message"}` | 유효성·앱 오류 (`_ws_error` 형식) |
| `{"type":"ping"}` | 무진행 15초마다 연결 확인 |

연결이 끊겨도 답은 끝까지 만들어 대화 기록에 저장된다.

## NDJSON 스트림 (한 줄에 JSON 하나, `application/x-ndjson`)

| 스트림 | 첫 줄 | 중간 줄 | 마지막 줄 |
|---|---|---|---|
| `GET /api/v1/search/stream?kind=&q=&top_k=` | `{"type":"start","query","disclaimer"}` | API가 먼저 답한 순서대로 결과 줄 (`services/search.unified_search_stream`) | 스트림 종료 (별도 done 없음) |
| `POST /api/v1/chat/stream` | `ChatEvent` (`schemas/chat.py`): `status·thinking·thought·reasoning·tool·tool_done·answering·delta` | 같다 | `{"type":"done","response"}` 또는 `{"type":"error","error"}` (표준 오류 형식) |
| `POST /api/v1/ocr/envelope/stream` | `OcrEnvelopeEvent` (`schemas/ocr.py`): `step` (`prepare→read→match→(reread)→finish`) → `lines` (읽은 줄 수만, 글자 내용 없음) | 같다 | `{"type":"done","result"}` 또는 `{"type":"error","error"}` |

공통 헤더: `Cache-Control: no-cache`, `X-Accel-Buffering: no`.
약 봉투 스트림은 사진 검사 오류는 스트림 시작 전이라 일반 오류 응답으로 돌려준다.

## 픽스처 비교 제외 규칙 (`fixtures.json`)

- `<VOLATILE>`: `request_id`, `access_token`/`token`, `*_at` 시각 필드. 매번 바뀌므로 비교에서 제외.
- 비밀번호는 `<REDACTED>` 로만 기록. 실제 값·토큰을 픽스처에 남기지 않는다.
- `plant_disabled`는 501(`NotImplementedYet`)이 정상이다.
