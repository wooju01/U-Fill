"""환경 설정. 모든 설정값은 .env(또는 환경 변수)에서 읽는다. 코드에 기본 접속 정보를 두지 않는다."""

from functools import lru_cache

from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    model_config = SettingsConfigDict(env_file=".env", env_file_encoding="utf-8", extra="ignore")

    # DB 접속 문자열 (필수)
    database_url: str

    # true면 LLM·임베딩·OCR·공공데이터 API를 모두 mock으로 사용
    use_mock: bool

    # 부분별 mock 전환. 비워 두면 USE_MOCK을 따른다.
    # 예: USE_MOCK=true 상태에서 MOCK_EMBEDDING=false, MOCK_DRUG_DB=false로 약 검색만 실제로 쓴다.
    mock_llm: bool | None = None
    mock_embedding: bool | None = None
    mock_drug_db: bool | None = None  # 사람 약 목록·상세(F02)와 통합 검색(F06)을 DB에서 읽을지

    # llama.cpp llama-server 라우터 주소 (포트 하나, scripts/start_llm.sh)
    llm_base_url: str
    # 요청의 "model" 값 = scripts/llm-models.ini의 섹션 이름. 이 값에 따라 라우터가 모델을 교체한다
    chat_model: str
    embed_model: str
    embedding_dim: int

    # 공공데이터포털 API 키 (mock 모드에서는 비어 있어도 됨)
    data_go_kr_api_key: str = ""
    # 식약처 e약은요(의약품개요정보) 목록 조회 주소
    e_drug_api_url: str = ""
    # 식약처 DUR 품목정보 (서비스 주소, 인증키는 data.go.kr에서 따로 받은 키)
    dur_api_url: str = ""
    dur_api_key: str = ""
    # 농림축산검역본부 동물의약품 허가 현황 (odcloud). 경로를 비우면 3037261의 2019-09-30 자료
    animal_api_url: str = ""
    animal_api_path: str = ""
    animal_api_key: str = ""

    # 외부 호출 타임아웃(초)
    request_timeout_seconds: float

    log_level: str = "INFO"

    # 확장 기능: 식물용 약 정보 (기본 비활성화)
    enable_plant: bool = False

    def is_mock(self, part: str) -> bool:
        """part("llm", "embedding", "drug_db")의 mock 여부. 따로 정하지 않았으면 USE_MOCK을 따른다."""
        value = getattr(self, f"mock_{part}")
        return self.use_mock if value is None else value


@lru_cache
def get_settings() -> Settings:
    """설정 객체를 한 번만 만들어 재사용한다."""
    return Settings()
