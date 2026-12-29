"""부분별 mock 설정(MOCK_*)에 따라 mock 또는 실제 구현을 고른다."""

from app.core.config import Settings
from app.core.exceptions import NotImplementedYetError
from app.providers.drug_label.base import DrugLabelProvider
from app.providers.drug_label.mfds import MfdsDrugLabel
from app.providers.drug_label.mock import MockDrugLabel
from app.providers.drug_safety.base import DrugSafetyProvider
from app.providers.drug_safety.mfds import MfdsDrugSafety
from app.providers.drug_safety.mock import MockDrugSafety
from app.providers.embedding.base import EmbeddingProvider
from app.providers.embedding.llamacpp import LlamaCppEmbedding
from app.providers.embedding.mock import MockEmbedding
from app.providers.llm.base import LLMProvider
from app.providers.llm.llamacpp import LlamaCppLLM
from app.providers.llm.mock import MockLLM
from app.providers.ocr.base import OCRProvider
from app.providers.ocr.mock import MockEnvelopeOCR, MockOCR
from app.providers.ocr.surya import SuryaOCR
from app.providers.pharmacy.base import PlaceKind
from app.providers.pharmacy.mcp_client import McpPharmacyFinder, PharmacyCache, pharmacy_server_params
from app.providers.public_data.base import PillIdClient, PublicDataClient
from app.providers.public_data.animal_api import AnimalApiClient
from app.providers.public_data.dur import DurApiClient
from app.providers.public_data.e_drug import EDrugApiClient
from app.providers.public_data.mock import MockPillIdClient, MockPublicDataClient
from app.providers.public_data.pill_id import PillIdApiClient
from app.providers.rerank.base import Reranker
from app.providers.rerank.llamacpp import LlamaCppReranker
from app.providers.rerank.mock import MockReranker
from app.providers.vision.base import VisionProvider
from app.providers.vision.mock import MockVision
from app.providers.vision.llamacpp import LlamaVision
from app.providers.web_search.base import WebSearchProvider
from app.providers.web_search.mock import MockWebSearch
from app.mcp_servers.encyclopedia import SUGGEST_TOOL_NAME
from app.mcp_servers.encyclopedia import TOOL_NAME as ENCYCLOPEDIA_TOOL
from app.prompts import overview_think_budget_for, think_budget_for
from app.mcp_servers.pharmacy import make_server as make_pharmacy_server
from app.prompts.loader import model_defaults
from app.providers.web_search.mcp_client import MCPWebSearch, encyclopedia_server_params


def make_llm(settings: Settings, model: str | None = None) -> LLMProvider:
    """채팅 모델 연결. model을 비우면 models.jsonc의 기본 채팅 모델."""
    if settings.is_mock("llm"):
        return MockLLM()
    name = model or model_defaults()[0]
    return LlamaCppLLM(
        settings.llm_base_url, name,
        settings.request_timeout_seconds, settings.chat_max_tokens,
        think_budget=think_budget_for(name),
        overview_think_budget=overview_think_budget_for(name),
        # 어댑터는 기본 채팅 모델(medgemma2)에 학습한 것이라 그 모델일 때만
        plan_lora=settings.question_plan_lora and name == "medgemma2",
    )


def make_embedding(settings: Settings) -> EmbeddingProvider:
    """임베딩 연결. models.jsonc의 기본 임베딩 모델을 쓴다."""
    if settings.is_mock("embedding"):
        return MockEmbedding(settings.embedding_dim)
    return LlamaCppEmbedding(
        settings.llm_base_url, model_defaults()[1], settings.embedding_dim, settings.request_timeout_seconds
    )


def make_reranker(settings: Settings) -> Reranker:
    """리랭커 연결 (임베딩과 같은 라우터라 MOCK_EMBEDDING을 따른다)."""
    if settings.is_mock("embedding"):
        return MockReranker()
    return LlamaCppReranker(settings.llm_base_url, settings.request_timeout_seconds)


def make_ocr(settings: Settings) -> OCRProvider:
    """채팅 사진 첨부(약 이름 찾기)용 OCR: 약 봉투 분석과 같은 Surya 2.5 서버 (MOCK_OCR=true면 mock)."""
    if settings.is_mock("ocr"):
        return MockOCR()
    return make_envelope_ocr(settings)


def make_envelope_ocr(settings: Settings) -> OCRProvider:
    """약 봉투 사진 분석(F05)용 OCR: MOCK_OCR=false면 8080 라우터의 Surya 2.5. 채팅 사진 첨부는 make_ocr를 그대로 쓴다."""
    if settings.is_mock("ocr"):
        return MockEnvelopeOCR()
    # OCR_BASE_URL을 비우면 라우터(LLM_BASE_URL)를 쓴다 — Surya가 8080에 함께 있어서 따로 적지 않아도 된다
    return SuryaOCR(settings.ocr_base_url or settings.llm_base_url, settings.ocr_model, settings.ocr_timeout_seconds)


def make_vision(settings: Settings) -> VisionProvider:
    """알약 사진 읽기: MOCK_VISION=false면 8080 라우터의 MedGemma 2 E4B (겉모습·각인)."""
    if settings.is_mock("vision"):
        return MockVision()
    return LlamaVision(
        settings.vision_base_url or settings.llm_base_url, settings.vision_model,
        settings.vision_timeout_seconds,
    )


def make_pill_id_client(settings: Settings) -> PillIdClient:
    """식약처 낱알식별 정보: 약 데이터가 mock이거나 키가 없으면 예시 알약."""
    if settings.is_mock("drug_db") or not settings.pill_id_api_key:
        return MockPillIdClient()
    return PillIdApiClient(settings.pill_id_api_url, settings.pill_id_api_key, settings.drug_label_timeout_seconds)


def make_public_data(settings: Settings) -> PublicDataClient:
    """건강기능식품(F04, 화면 탭은 뺌)만 쓰는 예시 데이터. 실제 공공 API는 약마다 따로 연결했다
    (e약은요·DUR·허가정보·검역본부 — providers/public_data, drug_label). 건강기능식품 실제 연동은 아직 없다."""
    return MockPublicDataClient()


def make_web_search(settings: Settings) -> WebSearchProvider:
    if settings.is_mock("web"):
        return MockWebSearch()
    # 백과사전 MCP 서버(app/mcp_servers/encyclopedia.py)를 요청마다 stdio로 띄워 search_encyclopedia 도구를 부른다
    # (네이버·위키백과 중 무엇을 쓸지는 MCP 서버가 WEB_SEARCH_PROVIDER로 고른다)
    return MCPWebSearch(
        encyclopedia_server_params(), ENCYCLOPEDIA_TOOL, settings.request_timeout_seconds, suggest_tool=SUGGEST_TOOL_NAME
    )


def make_pharmacy_finder(settings: Settings, cache: PharmacyCache, kind: PlaceKind = "pharmacy") -> McpPharmacyFinder:
    """약국/병원 찾기(F13): 약국·병원 MCP 서버를 부른다. 예시 데이터일 때도 같은 MCP 도구를 거친다 (프로세스는 띄우지 않고 메모리에서)."""
    server = make_pharmacy_server(settings) if settings.is_mock("pharmacy") else pharmacy_server_params()
    # MCP 서버를 띄우는 시간(몇 초)까지 더해 기다린다
    return McpPharmacyFinder(server, settings.pharmacy_timeout_seconds + 10, cache, kind)


def make_drug_label(settings: Settings) -> DrugLabelProvider:
    if settings.is_mock("web"):
        return MockDrugLabel()
    # 공공데이터 API용 타임아웃을 따로 둔다 (LLM용 긴 타임아웃을 그대로 쓰지 않는다)
    timeout = settings.drug_label_timeout_seconds
    # 채팅이 오래 멈추지 않게 DUR은 다시 시도하지 않는다
    dur = (
        DurApiClient(settings.dur_api_url, settings.dur_api_key, timeout, retries=1)
        if settings.dur_api_url and settings.dur_api_key
        else None
    )
    return MfdsDrugLabel(
        settings.e_drug_api_url, settings.drug_permit_api_url, settings.data_go_kr_api_key, timeout, dur=dur
    )


def make_permit_search(settings: Settings) -> MfdsDrugLabel:
    """식약처 의약품 제품 허가정보 (약 봉투 분석의 실시간 조회용). mock 여부와 상관없이 실제 API를 부른다."""
    return MfdsDrugLabel(
        settings.e_drug_api_url,
        settings.drug_permit_api_url,
        settings.data_go_kr_api_key,
        settings.drug_label_timeout_seconds,
    )


def make_e_drug_client(settings: Settings) -> EDrugApiClient:
    """식약처 e약은요 API (적재 스크립트용). mock 여부와 상관없이 실제 API를 부른다."""
    return EDrugApiClient(settings.e_drug_api_url, settings.data_go_kr_api_key, settings.request_timeout_seconds)


def make_dur_client_once(settings: Settings, timeout: float) -> DurApiClient:
    """안에서 다시 시도하지 않는 DUR 클라이언트 (스트리밍 검색용, 다시 시도는 부르는 쪽이 한 번만 한다)."""
    return DurApiClient(settings.dur_api_url, settings.dur_api_key, timeout, retries=1)


def make_dur_client(settings: Settings) -> DurApiClient:
    """식약처 DUR 품목정보 API (적재 스크립트·제품명 즉시 조회용)."""
    return DurApiClient(settings.dur_api_url, settings.dur_api_key, settings.request_timeout_seconds)


def make_drug_safety(settings: Settings) -> DrugSafetyProvider:
    """내 정보 '복용 주의' 자료 (허가정보의 성분 양·마약류, DUR 성분정보의 기준). 약 데이터가 mock이면 예시 자료."""
    if settings.is_mock("drug_db"):
        return MockDrugSafety()
    if not (settings.drug_permit_api_url and settings.data_go_kr_api_key and settings.dur_api_url and settings.dur_api_key):
        raise NotImplementedYetError("복용 주의 확인은 DATA_GO_KR_API_KEY, DUR_API_URL, DUR_API_KEY 설정이 필요합니다.")
    return MfdsDrugSafety(
        settings.drug_permit_api_url,
        settings.data_go_kr_api_key,
        settings.dur_ingredient_api_url,
        settings.dur_api_key,
        # 다시 시도는 저장하는 쪽(drug_safety_store)이 줄 맨 뒤에서 한다
        DurApiClient(settings.dur_api_url, settings.dur_api_key, settings.request_timeout_seconds, retries=1),
        settings.drug_label_timeout_seconds,
    )


def make_animal_client(settings: Settings, retries: int = 3) -> AnimalApiClient:
    """농림축산검역본부 동물의약품 허가 현황 API (제품명 실시간 조회용)."""
    return AnimalApiClient(
        settings.animal_api_url, settings.animal_api_path, settings.animal_api_key, settings.request_timeout_seconds, retries
    )
