"""FastAPI 의존성: 설정에 맞는 프로바이더와 저장소를 라우터에 넘긴다."""

from fastapi import Depends

from app.core.config import Settings, get_settings
from app.db.database import check_db_connection
from app.providers import factory
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.public_data.mock import MOCK_DRUGS
from app.rag.retriever import MockRetriever, PgVectorRetriever, Retriever
from app.services.my_meds import InMemoryMyMedsStore, MyMedsStore, demo_seed

# 시연용 가짜 프로필 (로그인 없음)
DEMO_PROFILE_ID = "demo"

# mock 복약 저장소 (서버 재시작 시 초기화)
_my_meds_store = InMemoryMyMedsStore(demo_seed(DEMO_PROFILE_ID))


def llm_dep(settings: Settings = Depends(get_settings)) -> LLMProvider:
    return factory.make_llm(settings)


def embedding_dep(settings: Settings = Depends(get_settings)) -> EmbeddingProvider:
    return factory.make_embedding(settings)


def ocr_dep(settings: Settings = Depends(get_settings)) -> OCRProvider:
    return factory.make_ocr(settings)


def public_data_dep(settings: Settings = Depends(get_settings)) -> PublicDataClient:
    return factory.make_public_data(settings)


def retriever_dep(settings: Settings = Depends(get_settings)) -> Retriever:
    return MockRetriever(MOCK_DRUGS) if settings.use_mock else PgVectorRetriever()


def my_meds_store_dep() -> MyMedsStore:
    # TODO: USE_MOCK=false일 때 my_meds 테이블 저장소로 교체
    return _my_meds_store


def profile_id_dep() -> str:
    return DEMO_PROFILE_ID


def db_status_dep() -> bool:
    """테스트에서 덮어쓸 수 있도록 의존성으로 분리."""
    return check_db_connection()
