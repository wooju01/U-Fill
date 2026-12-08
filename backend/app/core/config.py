"""환경 설정. 모든 설정값은 .env(또는 환경 변수)에서 읽는다. 코드에 기본 접속 정보를 두지 않는다."""

from functools import lru_cache

from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    model_config = SettingsConfigDict(env_file=".env", env_file_encoding="utf-8", extra="ignore")

    # DB 접속 문자열 (필수)
    database_url: str

    # true면 LLM·임베딩·OCR·공공데이터 API를 모두 mock으로 사용
    use_mock: bool

    # llama.cpp llama-server 라우터 주소 (포트 하나, scripts/start_llm.sh)
    llm_base_url: str
    # 요청의 "model" 값 = scripts/llm-models.ini의 섹션 이름. 이 값에 따라 라우터가 모델을 교체한다
    chat_model: str
    embed_model: str
    embedding_dim: int

    # 공공데이터포털 API 키 (mock 모드에서는 비어 있어도 됨)
    data_go_kr_api_key: str = ""

    # 외부 호출 타임아웃(초)
    request_timeout_seconds: float

    log_level: str = "INFO"

    # 확장 기능: 식물용 약 정보 (기본 비활성화)
    enable_plant: bool = False


@lru_cache
def get_settings() -> Settings:
    """설정 객체를 한 번만 만들어 재사용한다."""
    return Settings()
