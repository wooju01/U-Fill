"""환경 설정. 모든 설정값은 .env(또는 환경 변수)에서 읽는다. 코드에 기본 접속 정보를 두지 않는다."""

from functools import lru_cache
from typing import Literal

from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    # env_ignore_empty: `USE_MOCK_LLM=`처럼 값이 비어 있으면 없는 것으로 보고 기본값을 쓴다
    model_config = SettingsConfigDict(env_file=".env", env_file_encoding="utf-8", extra="ignore", env_ignore_empty=True)

    # DB 접속 문자열 (필수)
    database_url: str

    # true면 LLM·임베딩·OCR·공공데이터 API를 모두 mock으로 사용
    use_mock: bool
    # LLM·임베딩만 따로 정한다. 비우면 USE_MOCK을 따른다.
    # 예: USE_MOCK=true + USE_MOCK_LLM=false → 공공데이터는 mock, AI는 실제 llama.cpp
    use_mock_llm: bool | None = None
    # 채팅 답변 최대 토큰 수
    chat_max_tokens: int = 512

    # llama.cpp llama-server 라우터 주소 (포트 하나, scripts/start_llm.sh)
    llm_base_url: str
    # 요청의 "model" 값 = scripts/llm-models.ini의 섹션 이름. 이 값에 따라 라우터가 모델을 교체한다
    chat_model: str
    embed_model: str
    embedding_dim: int

    # 채팅 외부 보충 조회(식약처 약 설명서 + 백과사전 MCP 서버)만 따로 정한다. 비우면 USE_MOCK을 따른다.
    use_mock_web: bool | None = None
    # 백과사전 검색 구현: naver(네이버 지식백과) 또는 wikipedia(한국어 위키백과)
    web_search_provider: Literal["naver", "wikipedia"] = "wikipedia"
    # 네이버 지식백과 (NAVER API HUB). 키는 NCP 콘솔에서 발급, .env에만 넣는다
    naver_api_url: str = "https://naverapihub.apigw.ntruss.com"
    naver_api_key_id: str = ""
    naver_api_key: str = ""
    # 위키백과 API 주소
    wiki_api_url: str = "https://ko.wikipedia.org/w/api.php"
    # 위키미디어 정책상 필수: 앱 이름 + 연락처(URL 또는 이메일). 비우면 위키백과 검색을 하지 않는다
    wiki_user_agent: str = ""
    # 채팅 근거로 쓸 웹 검색 결과 수
    web_search_max_results: int = 3

    # 공공데이터포털 API 키 (mock 모드에서는 비어 있어도 됨)
    data_go_kr_api_key: str = ""
    # 식약처 e약은요(의약품개요정보) — 채팅 약 설명서 조회 1단계 (일반의약품)
    e_drug_api_url: str = "https://apis.data.go.kr/1471000/DrbEasyDrugInfoService/getDrbEasyDrugList"
    # 식약처 의약품 제품 허가정보 상세 — 2단계 (전문의약품 포함). 비우면 건너뛴다
    drug_permit_api_url: str = "https://apis.data.go.kr/1471000/DrugPrdtPrmsnInfoService08/getDrugPrdtPrmsnDtlInq08"

    # 외부 호출 타임아웃(초)
    request_timeout_seconds: float
    # 식약처 약 설명서 조회 타임아웃(초). 공공데이터포털은 보통 1초 안에 답하지만 느릴 때는 20~30초 걸린다
    drug_label_timeout_seconds: float = 15.0

    log_level: str = "INFO"

    # 확장 기능: 식물용 약 정보 (기본 비활성화)
    enable_plant: bool = False


    @property
    def llm_mock(self) -> bool:
        """LLM·임베딩을 mock으로 쓸지 (USE_MOCK_LLM이 없으면 USE_MOCK)."""
        return self.use_mock if self.use_mock_llm is None else self.use_mock_llm

    @property
    def web_mock(self) -> bool:
        """채팅 외부 보충 조회(식약처 약 설명서·백과사전)를 mock으로 쓸지 (USE_MOCK_WEB이 없으면 USE_MOCK)."""
        return self.use_mock if self.use_mock_web is None else self.use_mock_web


@lru_cache
def get_settings() -> Settings:
    """설정 객체를 한 번만 만들어 재사용한다."""
    return Settings()
