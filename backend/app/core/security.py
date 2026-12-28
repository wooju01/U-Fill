"""비밀번호 해싱(bcrypt)과 JWT 발급·검증. FastAPI·DB에 의존하지 않는다."""

from dataclasses import dataclass
from datetime import datetime, timedelta, timezone

import bcrypt
import jwt


def hash_password(password: str) -> str:
    """비밀번호를 bcrypt 해시로 바꾼다 (원문은 어디에도 저장하지 않음)."""
    return bcrypt.hashpw(password.encode("utf-8"), bcrypt.gensalt()).decode("utf-8")


def verify_password(password: str, password_hash: str) -> bool:
    """입력 비밀번호가 저장된 해시와 맞는지 확인한다."""
    try:
        return bcrypt.checkpw(password.encode("utf-8"), password_hash.encode("utf-8"))
    except ValueError:
        return False


# 존재하지 않는 계정으로 로그인해도 bcrypt 검증을 한 번 돌리기 위한 더미 해시.
# 타이밍 차이로 계정 존재 여부를 알아내는 공격을 막는다.
_DUMMY_PASSWORD_HASH = bcrypt.hashpw(b"u-fill-unknown-user-dummy", bcrypt.gensalt()).decode("utf-8")


def verify_against_dummy(password: str) -> None:
    """없는 계정 로그인 시 호출한다. 결과는 버리고 검증 시간만 맞춘다."""
    verify_password(password, _DUMMY_PASSWORD_HASH)


def create_access_token(
    *, subject: str, sid: str, secret_key: str, expires_minutes: int, login_at: datetime | None = None
) -> str:
    """로그인 토큰(JWT, HS256)을 만든다. subject는 사용자 id, sid는 세션(기기별 로그인) id다.

    login_at은 최초 로그인 시각으로, 슬라이딩 갱신 때 그대로 물려받아 절대 수명을 잰다.
    """
    now = datetime.now(timezone.utc)
    # login_at은 예약 클레임이 아니라 datetime을 그대로 넣으면 직렬화가 터지므로 정수로 저장한다.
    first_login = login_at or now
    payload = {
        "sub": subject,
        "sid": sid,
        "iat": now,
        "exp": now + timedelta(minutes=expires_minutes),
        "login_at": int(first_login.timestamp()),
    }
    return jwt.encode(payload, secret_key, algorithm="HS256")


@dataclass(frozen=True)
class TokenClaims:
    """검증된 토큰의 내용. subject는 사용자 id, sid는 세션 id, login_at은 최초 로그인 시각이다."""

    subject: str
    sid: str
    login_at: datetime


def _as_utc(value: object) -> datetime | None:
    """PyJWT가 숫자로 돌려주는 시각 클레임을 datetime으로 바꾼다."""
    if isinstance(value, (int, float)):
        return datetime.fromtimestamp(value, tz=timezone.utc)
    if isinstance(value, datetime):
        return value if value.tzinfo else value.replace(tzinfo=timezone.utc)
    return None


def decode_access_token(token: str, secret_key: str) -> TokenClaims | None:
    """토큰을 검증하고 내용을 돌려준다. 유효하지 않거나 sid·login_at이 없으면(구 토큰) None."""
    try:
        payload = jwt.decode(token, secret_key, algorithms=["HS256"])
    except jwt.PyJWTError:
        return None
    subject = payload.get("sub")
    sid = payload.get("sid")
    login_at = _as_utc(payload.get("login_at"))
    if subject is None or sid is None or login_at is None:
        return None
    return TokenClaims(subject=str(subject), sid=str(sid), login_at=login_at)
