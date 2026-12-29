"""로그인(로컬 ID/PW + JWT) 요청·응답 모델."""

from datetime import datetime

from pydantic import BaseModel, Field, field_validator

from app.schemas.common import ApiResponse

# bcrypt는 72바이트까지만 처리한다. 그 이상은 해싱이 실패하므로 경계에서 막는다.
_MAX_PASSWORD_BYTES = 72

# 흔한 비밀번호 (유출 목록 상위). 길이와 별개로 가입·로그인을 막는다.
_COMMON_PASSWORDS = frozenset(
    {
        "password",
        "password123",
        "password1",
        "12345678",
        "123456789",
        "1234567890",
        "qwerty",
        "qwerty123",
        "abc123",
        "11111111",
        "letmein",
        "welcome",
        "welcome123",
        "admin123",
        "test1234",
    }
)


def _check_password_bytes(v: str) -> str:
    """bcrypt 한계(72바이트)와 흔한 비밀번호를 검사한다."""
    if len(v.encode("utf-8")) > _MAX_PASSWORD_BYTES:
        raise ValueError("비밀번호는 72바이트 이하로 입력하세요.")
    if any(ord(ch) < 32 or ord(ch) == 127 for ch in v):
        # NUL 등 제어문자는 bcrypt 처리와 로그인 검증이 어긋나 계정이 잠길 수 있어 미리 막는다.
        raise ValueError("비밀번호에 제어문자를 쓸 수 없습니다.")
    if v.lower() in _COMMON_PASSWORDS:
        raise ValueError("너무 흔한 비밀번호입니다. 다른 비밀번호를 사용하세요.")
    return v


class SignupRequest(BaseModel):
    login_id: str = Field(min_length=3, max_length=50)
    password: str = Field(min_length=8, max_length=100)
    nickname: str | None = Field(default=None, max_length=50)

    @field_validator("password")
    @classmethod
    def _password_policy(cls, v: str) -> str:
        return _check_password_bytes(v)


class LoginRequest(BaseModel):
    login_id: str = Field(min_length=1, max_length=50)
    password: str = Field(min_length=1, max_length=100)

    @field_validator("password")
    @classmethod
    def _password_policy(cls, v: str) -> str:
        return _check_password_bytes(v)


class User(BaseModel):
    """저장소용 사용자 (비밀번호 해시 포함, 응답으로 그대로 내보내지 않음)."""

    id: int
    login_id: str
    password_hash: str
    nickname: str | None = None
    created_at: datetime


class UserPublic(BaseModel):
    """공개용 사용자 정보 (비밀번호 해시 없음)."""

    id: int
    login_id: str
    nickname: str | None = None
    created_at: datetime


class SignupResponse(ApiResponse):
    user: UserPublic


class LoginResponse(ApiResponse):
    access_token: str
    token_type: str = "bearer"


class MeResponse(ApiResponse):
    user: UserPublic


class LogoutResponse(ApiResponse):
    message: str = "로그아웃했습니다."


class WithdrawAccountResponse(ApiResponse):
    """회원탈퇴 결과. 계정과 저장된 모든 사용자 정보를 함께 지운다."""

    deleted_medications: int = 0
    deleted_visits: int = 0
    deleted_memos: int = 0
    deleted_consents: int = 0
    deleted_conversations: int = 0
    deleted_analysis_photos: int = 0
