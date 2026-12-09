"""FastAPI 의존성: 설정(USE_MOCK)에 맞는 프로바이더와 저장소를 골라 라우터에 넘긴다."""

from collections.abc import Iterator

from fastapi import Depends
from sqlalchemy.orm import Session

from app.core.config import Settings, get_settings
from app.db.database import check_db_connection, get_sessionmaker
from app.core.exceptions import AppError
from app.prompts import ChatPrompts, prompts_for
from app.providers import factory
from app.providers.drug_label.base import DrugLabelProvider
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.public_data.mock import MOCK_DRUGS
from app.providers.web_search.base import WebSearchProvider
from app.rag.retriever import MockRetriever, PgVectorRetriever, Retriever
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


def retriever_dep(settings: Settings = Depends(get_settings)) -> Retriever:
    return MockRetriever(MOCK_DRUGS) if settings.use_mock else PgVectorRetriever()


# ---------- DB · 저장소 ----------

def db_session_dep() -> Iterator[Session]:
    """요청마다 DB 세션 하나. mock 모드에서는 쓰지 않는다."""
    session = get_sessionmaker()()
    try:
        yield session
    finally:
        session.close()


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
