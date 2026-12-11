# 규칙

## 코드
1. 모든 API 요청·응답은 Pydantic 모델로 정의한다. 성공 응답은 `ApiResponse`를 상속해 `disclaimer`를 포함한다.
2. 오류 응답은 `{code, message, status, request_id, details}` 형식. 서비스에서는 `core/exceptions.py`의 `AppError`(또는 `NotFoundError`, `NotImplementedYetError`)를 던진다.
3. 설정값(DB 접속, 서버 주소, API 키, 타임아웃)은 코드에 쓰지 않고 `.env`에서 `core/config.py`로 읽는다. 새 변수는 `.env.example`에 이름만 추가한다.
4. 외부 연동은 "인터페이스 + mock" 구조, 부분별 `MOCK_<이름>`으로 전환(`Settings.is_mock`, 적지 않으면 실제 — 전체 전환 `USE_MOCK`은 없앰). 설정이 빠지거나 실제 구현이 없으면 `NotImplementedYetError`(501). 테스트는 `conftest.py`가 모두 mock으로 고정.
5. 코드 주석은 한국어로 단다.
6. mock 약 데이터는 실제 제품명이 아닌 "(예시)" 이름을 쓴다.
7. Frontend는 JavaScript(JSX)만 쓴다. TypeScript 파일을 만들지 않는다. API 경로·화면 경로는 `constants/`에만 적는다.

## 테스트
- API마다 `backend/tests/test_<이름>.py`. `conftest.py`가 mock 설정을 넣고 DB 상태를 down으로 고정한다.
- `assert_ok`(disclaimer 확인), `assert_error`(표준 오류 형식 확인) 헬퍼를 쓴다.

## 비밀값
- `.env`는 커밋하지 않는다 (`.gitignore` 처리됨). API 키는 `backend/.env`에만 넣는다.
- `.env.example`에는 값 없이 이름만.
- 비밀번호·토큰 등 비밀 입력은 오류 응답(`details` 포함)에 평문으로 남기지 않는다.
- bcrypt 입력은 72바이트를 넘을 수 없으므로 비밀번호 길이 검사는 바이트 기준으로 한다.

## Git
- 여러 명이 `main`에 직접 올린다. 작업 시작 전과 푸시 전에 `git pull --rebase`.
- 푸시가 거절되면 강제 푸시(`--force`)하지 말고 pull --rebase 후 충돌을 해결한다.
- 커밋 메시지: `feat:`, `fix:`, `docs:`, `refactor:`, `chore:` 접두어 + 한국어 설명.
