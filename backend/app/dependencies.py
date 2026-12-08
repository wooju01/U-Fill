"""FastAPI 의존성: 설정(USE_MOCK)에 맞는 프로바이더와 저장소를 골라 라우터에 넘긴다."""

from collections.abc import Iterator

import logging
from collections.abc import Callable

from fastapi import BackgroundTasks, Depends
from sqlalchemy.orm import Session

from app.core.config import Settings, get_settings
from app.db.database import check_db_connection, get_sessionmaker
from app.providers import factory
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.public_data.mock import MOCK_DRUGS, MockPublicDataClient
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.providers.public_data.e_drug import SOURCE as E_DRUG_SOURCE
from app.services import drug_loader
from app.rag.retriever import MockRetriever, PgVectorRetriever, Retriever
from app.repositories.drugs import DrugsRepository, SqlDrugsRepository
from app.repositories.my_meds import InMemoryMyMedsRepository, MyMedsRepository, SqlMyMedsRepository, demo_seed
from app.repositories.ocr_jobs import InMemoryOcrJobsRepository, OcrJobsRepository, SqlOcrJobsRepository

# 시연용 가짜 프로필 (로그인 없음)
DEMO_PROFILE_ID = "demo"

# mock 저장소 (서버 재시작 시 초기화)
_my_meds_memory = InMemoryMyMedsRepository(demo_seed(DEMO_PROFILE_ID))
_ocr_jobs_memory = InMemoryOcrJobsRepository()


# ---------- 외부 연동 ----------

def llm_dep(settings: Settings = Depends(get_settings)) -> LLMProvider:
    return factory.make_llm(settings)


def embedding_dep(settings: Settings = Depends(get_settings)) -> EmbeddingProvider:
    return factory.make_embedding(settings)


def ocr_dep(settings: Settings = Depends(get_settings)) -> OCRProvider:
    return factory.make_ocr(settings)


def public_data_dep(settings: Settings = Depends(get_settings)) -> PublicDataClient:
    return factory.make_public_data(settings)


# ---------- DB · 저장소 ----------

def db_session_dep() -> Iterator[Session]:
    """요청마다 DB 세션 하나. mock 모드에서는 쓰지 않는다."""
    session = get_sessionmaker()()
    try:
        yield session
    finally:
        session.close()


def drugs_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[DrugsRepository]:
    """사람 약 목록·상세(F02), 음식 주의(F10). MOCK_DRUG_DB=false면 DB(e약은요 적재 데이터)에서 읽는다."""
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


# 공공 API에서 이미 찾아본 제품명 (서버 재시작 시 초기화)
_looked_up_names: set[str] = set()


def _embed_in_background(drugs, settings: Settings) -> None:
    """요청이 끝난 뒤 새로 받은 약을 임베딩한다. 실패해도 일괄 적재 스크립트가 나중에 채운다."""
    try:
        with get_sessionmaker()() as session:
            drug_loader.embed_and_save(drugs, factory.make_embedding(settings), SqlDrugsRepository(session))
    except Exception:
        logging.getLogger(__name__).exception("백그라운드 임베딩 실패")


def name_loader_dep(
    background: BackgroundTasks, settings: Settings = Depends(get_settings)
) -> Iterator[Callable[[str], int] | None]:
    """DB에 없는 제품명을 e약은요 API에서 받아 와 저장하는 함수. mock 모드나 API 설정이 없으면 None."""
    apis = []
    if settings.e_drug_api_url and settings.data_go_kr_api_key:
        apis.append((factory.make_e_drug_client(settings), E_DRUG_SOURCE))
    if settings.dur_api_url and settings.dur_api_key:
        apis.append((factory.make_dur_client(settings), DUR_SOURCE))
    if settings.is_mock("drug_db") or not apis:
        yield None
        return
    for session in db_session_dep():

        def load(name: str) -> int:
            key = name.strip().lower()
            if not drug_loader.looks_like_product_name(name) or key in _looked_up_names:
                return 0
            _looked_up_names.add(key)  # 같은 이름은 서버를 다시 켤 때까지 한 번만 API로 찾는다
            new = drug_loader.fetch_and_save_by_name(apis, SqlDrugsRepository(session), name)
            if new:
                background.add_task(_embed_in_background, new, settings)
            return len(new)

        yield load


def my_meds_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[MyMedsRepository]:
    if settings.use_mock:
        yield _my_meds_memory
    else:
        yield from (SqlMyMedsRepository(s) for s in db_session_dep())


def ocr_jobs_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[OcrJobsRepository]:
    if settings.use_mock:
        yield _ocr_jobs_memory
    else:
        yield from (SqlOcrJobsRepository(s) for s in db_session_dep())


def profile_id_dep() -> str:
    return DEMO_PROFILE_ID


def db_status_dep() -> bool:
    """테스트에서 덮어쓸 수 있도록 의존성으로 분리."""
    return check_db_connection()
