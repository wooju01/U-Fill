"""로그인(로컬 ID/PW + JWT)."""

from fastapi import APIRouter, Depends

from app.dependencies import (
    analysis_photos_repo_dep,
    AuthContext,
    auth_context_dep,
    care_visits_repo_dep,
    chat_history_repo_dep,
    consents_repo_dep,
    current_user_dep,
    date_memos_repo_dep,
    medications_repo_dep,
    sessions_repo_dep,
    users_repo_dep,
)
from app.core.config import Settings, get_settings
from app.core.rate_limit import auth_rate_limit
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.analysis_photos import AnalysisPhotosRepository
from app.repositories.chat_history import ChatHistoryRepository
from app.repositories.consents import ConsentsRepository
from app.repositories.date_memos import DateMemosRepository
from app.repositories.medications import MedicationsRepository
from app.repositories.sessions import SessionsRepository
from app.repositories.users import UsersRepository
from app.schemas.auth import (
    LoginRequest,
    LoginResponse,
    LogoutResponse,
    MeResponse,
    SignupRequest,
    SignupResponse,
    UserPublic,
    WithdrawAccountResponse,
)
from app.services import auth as service

router = APIRouter(prefix="/api/v1/auth", tags=["인증"])


@router.post(
    "/signup", response_model=SignupResponse, status_code=201, dependencies=[Depends(auth_rate_limit("signup"))]
)
def signup(body: SignupRequest, repo: UsersRepository = Depends(users_repo_dep)) -> SignupResponse:
    return SignupResponse(user=service.signup(repo, body.login_id, body.password, body.nickname))


@router.post("/login", response_model=LoginResponse, dependencies=[Depends(auth_rate_limit("login"))])
def login(
    body: LoginRequest,
    repo: UsersRepository = Depends(users_repo_dep),
    settings: Settings = Depends(get_settings),
) -> LoginResponse:
    user, token = service.login(repo, body.login_id, body.password, settings.jwt_secret_key, settings.jwt_expire_minutes)
    return LoginResponse(access_token=token)


@router.get("/me", response_model=MeResponse)
def me(user: UserPublic = Depends(current_user_dep)) -> MeResponse:
    return MeResponse(user=user)


@router.post("/logout", response_model=LogoutResponse, dependencies=[Depends(auth_rate_limit("logout"))])
def logout(
    ctx: AuthContext = Depends(auth_context_dep),
    sessions: SessionsRepository = Depends(sessions_repo_dep),
) -> LogoutResponse:
    """로그아웃. 이 토큰의 세션(sid)을 폐기해 같은 세션 토큰을 모두 무효화한다."""
    service.logout(sessions, ctx.sid)
    return LogoutResponse()


@router.delete("/me", response_model=WithdrawAccountResponse)
def withdraw_account(
    ctx: AuthContext = Depends(auth_context_dep),
    user: UserPublic = Depends(current_user_dep),
    users: UsersRepository = Depends(users_repo_dep),
    meds_repo: MedicationsRepository = Depends(medications_repo_dep),
    visits_repo: CareVisitsRepository = Depends(care_visits_repo_dep),
    memos_repo: DateMemosRepository = Depends(date_memos_repo_dep),
    consents_repo: ConsentsRepository = Depends(consents_repo_dep),
    history_repo: ChatHistoryRepository = Depends(chat_history_repo_dep),
    sessions: SessionsRepository = Depends(sessions_repo_dep),
    analysis_photos: AnalysisPhotosRepository = Depends(analysis_photos_repo_dep),
) -> WithdrawAccountResponse:
    """회원탈퇴: 계정과 저장된 모든 사용자 정보(복약·진찰·메모·동의·대화)를 함께 지운다. 복구할 수 없다."""
    counts = service.withdraw_account(
        users, meds_repo, visits_repo, memos_repo, consents_repo, history_repo,
        sessions, user.id, ctx.sid, analysis_photos,
    )
    return WithdrawAccountResponse(**counts)
