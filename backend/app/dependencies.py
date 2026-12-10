"""FastAPI 의존성: 설정(USE_MOCK)에 맞는 프로바이더와 저장소를 골라 라우터에 넘긴다."""

import logging
import time
from collections.abc import Callable, Iterator
from concurrent.futures import ThreadPoolExecutor, as_completed
from concurrent.futures import TimeoutError as FuturesTimeout
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone

from fastapi import BackgroundTasks, Depends, Response
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from sqlalchemy.orm import Session

from app.core.config import Settings, get_settings
from app.core.exceptions import AppError
from app.core.security import create_access_token, decode_access_token
from app.db.database import check_db_connection, get_sessionmaker
from app.prompts import ChatPrompts, prompts_for
from app.providers import factory
from app.providers.drug_label.base import DrugLabelProvider
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.animal_csv import LISTED as ANIMAL_LISTED
from app.providers.public_data.animal_csv import SOURCE as ANIMAL_SOURCE
from app.providers.public_data.animal_csv import UNLISTED as ANIMAL_UNLISTED
from app.providers.public_data.base import PublicDataClient
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.providers.public_data.e_drug import SOURCE as E_DRUG_SOURCE
from app.providers.public_data.mock import MOCK_DRUGS, MockPublicDataClient
from app.providers.web_search.base import WebSearchProvider
from app.rag.retriever import MockRetriever, PgVectorRetriever, Retriever
from app.repositories.care_visits import (
    CareVisitsRepository,
    InMemoryCareVisitsRepository,
    SqlCareVisitsRepository,
)
from app.repositories.consents import ConsentsRepository, InMemoryConsentsRepository, SqlConsentsRepository
from app.repositories.date_memos import (
    DateMemosRepository,
    InMemoryDateMemosRepository,
    SqlDateMemosRepository,
)
from app.repositories.drugs import DrugsRepository, SqlDrugsRepository
from app.repositories.medications import InMemoryMedicationsRepository, MedicationsRepository, SqlMedicationsRepository
from app.repositories.ocr_jobs import InMemoryOcrJobsRepository, OcrJobsRepository, SqlOcrJobsRepository
from app.repositories.sessions import InMemorySessionsRepository, SessionsRepository, SqlSessionsRepository
from app.repositories.users import InMemoryUsersRepository, SqlUsersRepository, UsersRepository
from app.schemas.auth import UserPublic
from app.schemas.search import SearchHit
from app.services import drug_loader

# mock 저장소 (서버 재시작 시 초기화)
_care_visits_memory = InMemoryCareVisitsRepository()
_consents_memory = InMemoryConsentsRepository()
_date_memos_memory = InMemoryDateMemosRepository()
_medications_memory = InMemoryMedicationsRepository()
_ocr_jobs_memory = InMemoryOcrJobsRepository()
_users_memory = InMemoryUsersRepository()
_sessions_memory = InMemorySessionsRepository()

# Authorization: Bearer <토큰> 헤더를 읽는다 (없어도 오류를 내지 않고 None 반환)
_bearer_scheme = HTTPBearer(auto_error=False)


# ---------- 외부 연동 ----------

def llm_dep(settings: Settings = Depends(get_settings)) -> LLMProvider:
    return factory.make_llm(settings)


def prompts_dep(settings: Settings = Depends(get_settings)) -> ChatPrompts:
    """CHAT_MODEL에 맞춘 프롬프트 묶음. 없으면 다른 모델용 프롬프트를 쓰지 않고 오류를 낸다."""
    prompts = prompts_for(settings.chat_model)
    if prompts is None:
        raise AppError(
            "PROMPTS_NOT_FOUND",
            f"채팅 모델 '{settings.chat_model}'에 맞춘 프롬프트가 없어요. app/prompts/에 만들고 PROMPTS에 등록하세요.",
            500,
        )
    return prompts


def embedding_dep(settings: Settings = Depends(get_settings)) -> EmbeddingProvider:
    return factory.make_embedding(settings)


def ocr_dep(settings: Settings = Depends(get_settings)) -> OCRProvider:
    return factory.make_ocr(settings)


def public_data_dep(settings: Settings = Depends(get_settings)) -> PublicDataClient:
    return factory.make_public_data(settings)


def web_search_dep(settings: Settings = Depends(get_settings)) -> WebSearchProvider:
    return factory.make_web_search(settings)


def drug_label_dep(settings: Settings = Depends(get_settings)) -> DrugLabelProvider:
    return factory.make_drug_label(settings)


# ---------- DB · 저장소 ----------

def db_session_dep() -> Iterator[Session]:
    """요청마다 DB 세션 하나. mock 모드에서는 쓰지 않는다."""
    session = get_sessionmaker()()
    try:
        yield session
    finally:
        session.close()


def drugs_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[DrugsRepository]:
    """사람 약(F02)·동물용 약(F03) 목록·상세, 음식 주의(F10). MOCK_DRUG_DB=false면 DB(적재 데이터)에서 읽는다."""
    if settings.is_mock("drug_db"):
        yield MockPublicDataClient()
    else:
        yield from (SqlDrugsRepository(s) for s in db_session_dep())


def retriever_dep(settings: Settings = Depends(get_settings)) -> Iterator[Retriever]:
    """통합 검색(F06). MOCK_DRUG_DB=false면 pgvector로 찾는다."""
    if settings.is_mock("drug_db"):
        yield MockRetriever(MOCK_DRUGS)
    else:
        yield from (PgVectorRetriever(s) for s in db_session_dep())


# 공공 API에서 최근에 찾아본 (종류, 제품명) → 찾은 시각. 같은 검색을 짧은 시간에 되풀이해 API를 두드리지 않게
_looked_up: dict[tuple[str, str], float] = {}
LOOKUP_TTL_SECONDS = 600


def _embed_in_background(drugs, settings: Settings) -> None:
    """요청이 끝난 뒤 새로 받은 약을 임베딩한다. 실패해도 일괄 적재 스크립트가 나중에 채운다."""
    try:
        with get_sessionmaker()() as session:
            drug_loader.embed_and_save(drugs, factory.make_embedding(settings), SqlDrugsRepository(session))
    except Exception:
        logging.getLogger(__name__).exception("백그라운드 임베딩 실패")


def _complete_in_background(drugs, name: str, settings: Settings) -> None:
    """스트리밍 검색 뒤: 빠른 조회로 넣은 약의 전체 정보를 받아 채우고 임베딩한다."""
    try:
        with get_sessionmaker()() as session:
            drug_loader.complete_and_embed(
                drugs, name, factory.make_embedding(settings), SqlDrugsRepository(session), STREAM_FETCH_LIMIT
            )
    except Exception:
        logging.getLogger(__name__).exception("백그라운드 정보 채우기·임베딩 실패")


# 늦은 공공 API 응답을 뒤에서 기다리는 최대 시간(초)
LATE_API_WAIT = 120


def _save_late_in_background(future, na, name: str, settings: Settings) -> None:
    """스트리밍 검색에서 시간 안에 못 온 API 응답을 끝까지 기다려 저장하고 임베딩한다."""
    try:
        fetched = future.result(timeout=LATE_API_WAIT)
        with get_sessionmaker()() as session:
            repo = SqlDrugsRepository(session)
            shown, new = drug_loader.save_fetched(na, fetched, repo)
            _stream_cache[(na.source, name.strip().lower())] = (
                time.monotonic(), [_to_hit(d, i, na.kind, na.source) for d, i in shown]
            )
            if new:
                drug_loader.complete_and_embed(new, name, factory.make_embedding(settings), repo, STREAM_FETCH_LIMIT)
        logging.getLogger(__name__).info("늦은 API 응답 저장: %s %d건", na.source, len(shown))
    except Exception:
        logging.getLogger(__name__).warning("늦은 API 응답 저장 실패: %s", na.source, exc_info=True)


def _name_apis(settings: Settings) -> dict[str, list[drug_loader.NameApi]]:
    """종류별로 제품명을 실시간 조회할 API (설정이 있는 것만)."""
    apis: dict[str, list[drug_loader.NameApi]] = {"human": [], "animal": []}
    if settings.e_drug_api_url and settings.data_go_kr_api_key:
        apis["human"].append(drug_loader.NameApi(factory.make_e_drug_client(settings), E_DRUG_SOURCE, "human"))
    if settings.dur_api_url and settings.dur_api_key:
        dur = factory.make_dur_client(settings)
        # 스트리밍 검색은 목록만 먼저 보여 주고(빠름), 유형별 상세는 백그라운드에서 받아 채운다
        apis["human"].append(drug_loader.NameApi(dur, DUR_SOURCE, "human", quick=dur.quick()))
    if settings.animal_api_url and settings.animal_api_key:
        client = factory.make_animal_client(settings)
        # 최신 자료(15112723)가 아니면, DB(2023 목록)에 없던 약은 '2023 허가 목록에 없음'(허가 취소 가능성)으로 적어 넣는다
        status = ANIMAL_LISTED if client.is_latest else ANIMAL_UNLISTED
        apis["animal"].append(drug_loader.NameApi(client, ANIMAL_SOURCE, "animal", new_drug_status=status))
    return apis


def name_loader_dep(
    background: BackgroundTasks, settings: Settings = Depends(get_settings)
) -> Iterator[Callable[[str, str | None], int] | None]:
    """통합 검색어를 공공 API(사람: e약은요·DUR, 동물: 검역본부)에서 실시간으로 찾아 새 약을 저장하는 함수.

    mock 모드거나 API 설정이 하나도 없으면 None.
    """
    apis = _name_apis(settings)
    if settings.is_mock("drug_db") or not any(apis.values()):
        yield None
        return
    for session in db_session_dep():

        def load(name: str, kind: str | None) -> int:
            if not drug_loader.looks_like_product_name(name):
                return 0
            targets = [kind] if kind in apis else list(apis)
            key = (kind or "all", name.strip().lower())
            now = time.monotonic()
            if now - _looked_up.get(key, -LOOKUP_TTL_SECONDS) < LOOKUP_TTL_SECONDS:
                return 0
            _looked_up[key] = now
            chosen = [na for k in targets for na in apis[k]]
            try:
                new = drug_loader.fetch_and_save_by_name(chosen, SqlDrugsRepository(session), name)
            except Exception:
                # API가 잠깐 안 되면 DB에 있는 결과만 보여 준다
                logging.getLogger(__name__).warning("공공 API 실시간 조회 실패: %s", name, exc_info=True)
                session.rollback()
                return 0
            if new:
                background.add_task(_embed_in_background, new, settings)
            return len(new)

        yield load


# 스트리밍 검색에서 API 하나당 받아 오는 최대 건수
STREAM_FETCH_LIMIT = 50
# 스트리밍 검색에서 API 응답을 기다리는 최대 시간(초). 넘으면 그 API는 건너뛴다
STREAM_API_TIMEOUT = 10
# 최근 스트리밍 검색에서 제때 응답한 API 결과 (출처, 검색어) → (시각, 결과). 실패·지연한 API는 다음 검색에서 다시 부른다
_stream_cache: dict[tuple[str, str], tuple[float, list[SearchHit]]] = {}


def _to_hit(d, drug_id: int, kind: str, source: str) -> SearchHit:
    """API에서 받은 약 → 화면에 보여 줄 검색 결과 (효능 항목이 있으면 그것을 미리보기로)."""
    section = next((s for s in d.sections if s.section_type == "효능"), d.sections[0] if d.sections else None)
    return SearchHit(
        drug_id=drug_id, kind=kind, product_name=d.product_name,
        section_type=section.section_type if section else "효능",
        snippet=(section.body if section else "")[:300], score=1.0, source=source, match="name",
        permit_status=d.permit_status,
    )


def api_search_dep(
    background: BackgroundTasks, settings: Settings = Depends(get_settings)
) -> Iterator[Callable[[str, str | None], Iterator[tuple[str, list[SearchHit]]]] | None]:
    """통합 검색 스트리밍용: 검색어를 공공 API에 실시간으로 찾아, API 응답이 올 때마다 (출처, 결과)를 돌려주는 함수.

    DB에 없던 약은 바로 저장하고(임베딩 없이), 임베딩은 응답을 다 보낸 뒤 백그라운드로 한다.
    mock 모드거나 API 설정이 하나도 없으면 None (의미 검색만).
    """
    apis = _name_apis(settings)
    if settings.is_mock("drug_db") or not any(apis.values()):
        yield None
        return
    for session in db_session_dep():

        def search(name: str, kind: str | None) -> Iterator[tuple[str, list[SearchHit] | None]]:
            if not drug_loader.looks_like_product_name(name):
                return
            chosen = [na for k in ([kind] if kind in apis else list(apis)) for na in apis[k]]
            word = name.strip().lower()
            seen: set[int] = set()
            # 같은 검색어를 최근에 제때 응답한 API는 그때 결과를 바로 보여 주고, 나머지 API만 부른다
            now = time.monotonic()
            pending = []
            for na in chosen:
                cached = _stream_cache.get((na.source, word))
                if cached and now - cached[0] < LOOKUP_TTL_SECONDS:
                    hits = [h for h in cached[1] if h.drug_id not in seen]
                    seen.update(h.drug_id for h in cached[1])
                    yield na.source, hits
                else:
                    pending.append(na)
            if not pending:
                return
            repo = SqlDrugsRepository(session)
            # API들을 동시에 부르고, 먼저 응답한 API부터 저장해 보여 준다. STREAM_API_TIMEOUT 안에 안 오면 건너뛴다
            pool = ThreadPoolExecutor(max_workers=len(pending))
            futures = {pool.submit(drug_loader.quick_search, na, name, STREAM_FETCH_LIMIT): na for na in pending}
            try:
                for future in as_completed(futures, timeout=STREAM_API_TIMEOUT):
                    na = futures[future]
                    try:
                        shown, new = drug_loader.save_fetched(na, future.result(), repo)
                    except Exception:
                        # API 하나가 안 되면 건너뛰고 나머지 결과만 보여 준다
                        logging.getLogger(__name__).warning("공공 API 실시간 조회 실패: %s", na.source, exc_info=True)
                        session.rollback()
                        yield na.source, None
                        continue
                    if new:
                        background.add_task(_complete_in_background, new, name, settings)
                    all_hits = [_to_hit(d, i, na.kind, na.source) for d, i in shown]
                    _stream_cache[(na.source, word)] = (time.monotonic(), all_hits)
                    hits = [h for h in all_hits if h.drug_id not in seen]
                    seen.update(h.drug_id for h in all_hits)
                    yield na.source, hits
            except FuturesTimeout:
                for future, na in futures.items():
                    if not future.done():
                        # 화면은 기다리지 않고, 응답은 뒤에서 끝까지 받아 저장한다 (다음 검색·사람 약 탭에 나오게)
                        logging.getLogger(__name__).warning("공공 API 응답이 늦어 뒤에서 받음: %s", na.source)
                        background.add_task(_save_late_in_background, future, na, name, settings)
                        yield na.source, None
            finally:
                # 늦은 API를 기다리지 않는다 (요청은 뒤에서 끝나고 결과는 버림)
                pool.shutdown(wait=False, cancel_futures=True)

        yield search


def medications_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[MedicationsRepository]:
    if settings.use_mock_db:
        yield _medications_memory
    else:
        yield from (SqlMedicationsRepository(s) for s in db_session_dep())


def care_visits_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[CareVisitsRepository]:
    if settings.use_mock_db:
        yield _care_visits_memory
    else:
        yield from (SqlCareVisitsRepository(s) for s in db_session_dep())


def date_memos_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[DateMemosRepository]:
    if settings.use_mock_db:
        yield _date_memos_memory
    else:
        yield from (SqlDateMemosRepository(s) for s in db_session_dep())


def consents_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[ConsentsRepository]:
    if settings.use_mock_db:
        yield _consents_memory
    else:
        yield from (SqlConsentsRepository(s) for s in db_session_dep())


def ocr_jobs_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[OcrJobsRepository]:
    if settings.use_mock_db:
        yield _ocr_jobs_memory
    else:
        yield from (SqlOcrJobsRepository(s) for s in db_session_dep())


def users_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[UsersRepository]:
    if settings.use_mock_db:
        yield _users_memory
    else:
        yield from (SqlUsersRepository(s) for s in db_session_dep())


def sessions_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[SessionsRepository]:
    if settings.use_mock_db:
        yield _sessions_memory
    else:
        yield from (SqlSessionsRepository(s) for s in db_session_dep())


# 갱신된 토큰을 담는 응답 헤더. 프론트는 이 헤더가 있으면 저장된 토큰을 바꾼다.
REFRESHED_TOKEN_HEADER = "X-Access-Token"


@dataclass(frozen=True)
class AuthContext:
    """검증된 요청의 사용자 + 세션 id. 로그아웃은 sid를 폐기한다."""

    user: UserPublic
    sid: str


def auth_context_dep(
    response: Response,
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer_scheme),
    repo: UsersRepository = Depends(users_repo_dep),
    sessions: SessionsRepository = Depends(sessions_repo_dep),
    settings: Settings = Depends(get_settings),
) -> AuthContext:
    """Bearer 토큰을 검증하고 현재 로그인 사용자·세션을 돌려준다. 없거나 유효하지 않으면 401 오류."""
    if credentials is None:
        raise AppError("UNAUTHORIZED", "로그인이 필요합니다.", 401)
    claims = decode_access_token(credentials.credentials, settings.jwt_secret_key)
    try:
        user = repo.get_by_id(int(claims.subject)) if claims is not None else None
    except (TypeError, ValueError):
        user = None
    if user is None:
        raise AppError("INVALID_TOKEN", "유효하지 않은 토큰입니다.", 401)
    # 절대 수명: 갱신과 무관하게 최초 로그인부터 일정 시간이 지나면 재로그인 필요
    if datetime.now(timezone.utc) - claims.login_at > timedelta(hours=settings.jwt_absolute_lifetime_hours):
        raise AppError("SESSION_EXPIRED", "로그인 유효기간이 지났습니다. 다시 로그인하세요.", 401)
    if sessions.is_revoked(claims.sid):
        raise AppError("REVOKED_TOKEN", "로그아웃된 토큰입니다. 다시 로그인하세요.", 401)
    # 접속할 때마다 같은 세션(sid·최초 로그인 시각)으로 만료시간만 연장한다 (슬라이딩 세션)
    response.headers[REFRESHED_TOKEN_HEADER] = create_access_token(
        subject=str(user.id),
        sid=claims.sid,
        secret_key=settings.jwt_secret_key,
        expires_minutes=settings.jwt_expire_minutes,
        login_at=claims.login_at,
    )
    return AuthContext(
        user=UserPublic(id=user.id, login_id=user.login_id, nickname=user.nickname, created_at=user.created_at),
        sid=claims.sid,
    )


def current_user_dep(ctx: AuthContext = Depends(auth_context_dep)) -> UserPublic:
    """기존 라우터 호환용. 검증된 현재 로그인 사용자만 돌려준다."""
    return ctx.user


def db_status_dep() -> bool:
    """테스트에서 덮어쓸 수 있도록 의존성으로 분리."""
    return check_db_connection()
