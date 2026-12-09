"""USE_MOCK 값에 따라 mock 또는 실제 구현을 고른다."""

from app.core.config import Settings
from app.core.exceptions import NotImplementedYetError
from app.providers.drug_label.base import DrugLabelProvider
from app.providers.drug_label.mfds import MfdsDrugLabel
from app.providers.drug_label.mock import MockDrugLabel
from app.providers.embedding.base import EmbeddingProvider
from app.providers.embedding.llamacpp import LlamaCppEmbedding
from app.providers.embedding.mock import MockEmbedding
from app.providers.llm.base import LLMProvider
from app.providers.llm.llamacpp import LlamaCppLLM
from app.providers.llm.mock import MockLLM
from app.providers.ocr.base import OCRProvider
from app.providers.ocr.mock import MockOCR
from app.providers.ocr.paddle import PaddleOCRProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.public_data.mock import MockPublicDataClient
from app.providers.web_search.base import WebSearchProvider
from app.providers.web_search.mock import MockWebSearch
from app.mcp_servers.encyclopedia import SUGGEST_TOOL_NAME
from app.mcp_servers.encyclopedia import TOOL_NAME as ENCYCLOPEDIA_TOOL
from app.providers.web_search.mcp_client import MCPWebSearch, encyclopedia_server_params


def make_llm(settings: Settings) -> LLMProvider:
    if settings.llm_mock:
        return MockLLM()
    return LlamaCppLLM(
        settings.llm_base_url, settings.chat_model, settings.request_timeout_seconds, settings.chat_max_tokens
    )


def make_embedding(settings: Settings) -> EmbeddingProvider:
    if settings.llm_mock:
        return MockEmbedding(settings.embedding_dim)
    return LlamaCppEmbedding(
        settings.llm_base_url, settings.embed_model, settings.embedding_dim, settings.request_timeout_seconds
    )


def make_ocr(settings: Settings) -> OCRProvider:
    if settings.use_mock:
        return MockOCR()
    return PaddleOCRProvider()


def make_public_data(settings: Settings) -> PublicDataClient:
    if settings.use_mock:
        return MockPublicDataClient()
    # TODO: 공공데이터포털 실제 클라이언트 (DATA_GO_KR_API_KEY 사용)
    raise NotImplementedYetError("공공데이터 API 연동은 아직 구현되지 않았습니다. USE_MOCK=true로 실행하세요.")


def make_web_search(settings: Settings) -> WebSearchProvider:
    if settings.web_mock:
        return MockWebSearch()
    # 백과사전 MCP 서버(app/mcp_servers/encyclopedia.py)를 요청마다 stdio로 띄워 search_encyclopedia 도구를 부른다
    # (네이버·위키백과 중 무엇을 쓸지는 MCP 서버가 WEB_SEARCH_PROVIDER로 고른다)
    return MCPWebSearch(
        encyclopedia_server_params(), ENCYCLOPEDIA_TOOL, settings.request_timeout_seconds, suggest_tool=SUGGEST_TOOL_NAME
    )


def make_drug_label(settings: Settings) -> DrugLabelProvider:
    if settings.web_mock:
        return MockDrugLabel()
    # 공공데이터 API는 보통 몇 초 안에 답한다. LLM용 긴 타임아웃을 그대로 쓰지 않는다
    return MfdsDrugLabel(
        settings.e_drug_api_url,
        settings.drug_permit_api_url,
        settings.data_go_kr_api_key,
        min(settings.request_timeout_seconds, 10.0),
    )
