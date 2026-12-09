"""환경 설정. 모든 설정값은 .env(또는 환경 변수)에서 읽는다. 코드에 기본 접속 정보를 두지 않는다."""

from functools import lru_cache

from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    model_config = SettingsConfigDict(env_file=".env", env_file_encoding="utf-8", extra="ignore")

    # DB 접속 문자열 (필수)
    database_url: str

    # true면 LLM·임베딩·OCR·공공데이터 API를 모두 mock으로 사용
    use_mock: bool

    # true면 DB 대신 메모리 저장소를 사용 (실DB 전환 후 false)
    use_mock_db: bool = True

    # llama.cpp llama-server 주소 (채팅/임베딩 분리)
    chat_base_url: str
    embed_base_url: str
    embedding_dim: int

    # 공공데이터포털 API 키 (mock 모드에서는 비어 있어도 됨)
    data_go_kr_api_key: str = ""

    # 로그인 토큰(JWT) 서명 키. 실제 비밀값이므로 기본값을 두지 않는다
    jwt_secret_key: str

    # 로그인 토큰 유효 시간(분). 매 요청 슬라이딩 갱신된다
    jwt_expire_minutes: int = 60

    # 세션 절대 수명(시간). 갱신과 무관하게 최초 로그인부터 이 시간이 지나면 재로그인 필요
    jwt_absolute_lifetime_hours: int = 24

    # 외부 호출 타임아웃(초)
    request_timeout_seconds: float

    log_level: str = "INFO"

    # 확장 기능: 식물용 약 정보 (기본 비활성화)
    enable_plant: bool = False


@lru_cache
def get_settings() -> Settings:
    """설정 객체를 한 번만 만들어 재사용한다."""
    return Settings()
