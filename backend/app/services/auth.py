"""로그인 기능. 저장소는 인자로 받아 FastAPI·DB와 분리한다."""

import threading
import uuid
from datetime import datetime, timezone

from app.core.exceptions import AppError, NotFoundError
from app.core.security import create_access_token, hash_password, verify_against_dummy, verify_password
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.analysis_photos import AnalysisPhotosRepository
from app.repositories.chat_history import ChatHistoryRepository
from app.repositories.consents import ConsentsRepository
from app.repositories.date_memos import DateMemosRepository
from app.repositories.medications import MedicationsRepository
from app.repositories.sessions import SessionsRepository
from app.repositories.users import UsersRepository
from app.schemas.auth import User, UserPublic

# 가입 경쟁 방지: 중복 검사→id 발급→저장을 한 번에 묶는다 (메모리 저장소용. 실DB는 유니크 제약이 담당).
_signup_lock = threading.Lock()


def _to_public(user: User) -> UserPublic:
    """저장용 사용자를 공개용으로 바꾼다 (비밀번호 해시 제외)."""
    return UserPublic(id=user.id, login_id=user.login_id, nickname=user.nickname, created_at=user.created_at)


def signup(repo: UsersRepository, login_id: str, password: str, nickname: str | None) -> UserPublic:
    """회원가입. 아이디가 중복이면 409 오류."""
    if len(password.encode("utf-8")) > 72:
        # 스키마 검증을 우회해 직접 호출되는 경우를 위한 이중 방어 (bcrypt 72바이트 한계).
        raise AppError("PASSWORD_TOO_LONG", "비밀번호는 72바이트 이하로 입력하세요.", 422)
    # 해싱(약 270ms)은 공유 상태를 안 건드리니 락 밖에서 먼저 돌려 동시 가입이 병렬로 간다.
    # 성공·실패 경로 둘 다 정확히 한 번씩 돌아 타이밍 차이가 그대로 없다.
    password_hash = hash_password(password)
    with _signup_lock:
        if repo.get_by_login_id(login_id) is not None:
            # 입력 아이디를 메시지에 되돌려주지 않는다 (계정 열거·반사 공격 방지).
            raise AppError("DUPLICATE_LOGIN_ID", "이미 사용 중인 아이디입니다.", 409)
        user = User(
            id=repo.next_id(),
            login_id=login_id,
            password_hash=password_hash,
            nickname=nickname,
            created_at=datetime.now(timezone.utc),
        )
        return _to_public(repo.add(user))


def login(
    repo: UsersRepository, login_id: str, password: str, secret_key: str, expires_minutes: int
) -> tuple[UserPublic, str]:
    """로그인. 성공하면 (사용자 정보, JWT)를 돌려준다. 실패하면 401 오류."""
    user = repo.get_by_login_id(login_id)
    if user is None:
        # 없는 계정도 bcrypt 검증을 돌려 응답 시간 차이를 없앤다 (타이밍 오라클 방지).
        verify_against_dummy(password)
        raise AppError("INVALID_CREDENTIALS", "아이디 또는 비밀번호가 올바르지 않습니다.", 401)
    if not verify_password(password, user.password_hash):
        raise AppError("INVALID_CREDENTIALS", "아이디 또는 비밀번호가 올바르지 않습니다.", 401)
    # 로그인할 때마다 새 세션 id를 뽑는다 (기기별 로그아웃이 가능해짐)
    token = create_access_token(
        subject=str(user.id), sid=uuid.uuid4().hex, secret_key=secret_key, expires_minutes=expires_minutes
    )
    return _to_public(user), token


def logout(sessions: SessionsRepository, sid: str) -> None:
    """로그아웃. 해당 세션(sid)으로 발급된 토큰을 모두 폐기한다."""
    sessions.revoke(sid)


_withdraw_lock = threading.Lock()


def withdraw_account(
    users: UsersRepository,
    meds_repo: MedicationsRepository,
    visits_repo: CareVisitsRepository,
    memos_repo: DateMemosRepository,
    consents_repo: ConsentsRepository,
    history_repo: ChatHistoryRepository,
    sessions: SessionsRepository,
    user_id: int,
    sid: str,
    analysis_photos: AnalysisPhotosRepository | None = None,
) -> dict:
    """회원탈퇴: 계정과 저장된 모든 사용자 정보(복약·진찰·메모·동의·대화·분석 사진)를 함께 지운다. 복구할 수 없다."""
    if users.get_by_id(user_id) is None:
        raise NotFoundError("없는 계정이에요.")
    with _withdraw_lock:
        deleted_meds = meds_repo.delete_all(str(user_id))
        deleted_visits = visits_repo.delete_all(str(user_id))
        deleted_memos = memos_repo.delete_all(str(user_id))
        deleted_consents = consents_repo.delete_user(str(user_id))
        deleted_conversations = history_repo.delete_all_user(user_id)
        deleted_analysis = analysis_photos.delete_user(user_id) if analysis_photos is not None else 0
        sessions.revoke(sid)
        users.delete(user_id)
    return {
        "deleted_medications": deleted_meds,
        "deleted_visits": deleted_visits,
        "deleted_memos": deleted_memos,
        "deleted_consents": deleted_consents,
        "deleted_conversations": deleted_conversations,
        "deleted_analysis_photos": deleted_analysis,
    }
