"""환경 설정. 모든 설정값은 .env(또는 환경 변수)에서 읽는다. 코드에 기본 접속 정보를 두지 않는다."""

from functools import lru_cache
from typing import Literal

from pydantic import AliasChoices, Field
from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    # env_ignore_empty: `MOCK_LLM=`처럼 값이 비어 있으면 없는 것으로 보고 기본값을 쓴다
    # populate_by_name: 별칭(MOCK_LLM/USE_MOCK_LLM)이 있는 필드도 Settings(mock_llm=...)로 만들 수 있게 (테스트)
    model_config = SettingsConfigDict(
        env_file=".env", env_file_encoding="utf-8", extra="ignore", env_ignore_empty=True, populate_by_name=True
    )

    # DB 접속 문자열 (필수)
    database_url: str

    # true면 LLM·임베딩·OCR·공공데이터 API를 모두 mock으로 사용
    use_mock: bool
    # 채팅 답변 최대 토큰 수
    chat_max_tokens: int = 512

    # 부분별 mock 전환 (is_mock(part)로 읽는다). 비워 두면 USE_MOCK을 따른다.
    # 예: USE_MOCK=true 상태에서 MOCK_EMBEDDING=false, MOCK_DRUG_DB=false로 약 검색만 실제로 쓴다.
    # 예: USE_MOCK=true + MOCK_LLM=false → 공공데이터는 mock, AI(채팅·임베딩)는 실제 llama.cpp
    # 예전 이름 USE_MOCK_LLM·USE_MOCK_WEB도 그대로 읽는다 (브랜치를 합치기 전 .env가 깨지지 않게)
    mock_llm: bool | None = Field(default=None, validation_alias=AliasChoices("MOCK_LLM", "USE_MOCK_LLM", "mock_llm"))
    # 임베딩. 비우면 MOCK_LLM → USE_MOCK 순서로 따른다 (채팅과 같은 라우터 서버라서)
    mock_embedding: bool | None = None
    mock_drug_db: bool | None = None  # 사람 약 목록·상세(F02)와 통합 검색(F06)을 DB에서 읽을지
    # 채팅 외부 보충 조회(식약처 약 설명서 + 백과사전 MCP 서버)
    mock_web: bool | None = Field(default=None, validation_alias=AliasChoices("MOCK_WEB", "USE_MOCK_WEB", "mock_web"))
    # 약 봉투 사진 분석(F05)의 OCR. false면 Surya 2.5 서버(llama.cpp)로 읽는다. 채팅 사진 첨부는 따르지 않음
    mock_ocr: bool | None = None

    # Surya 2.5 llama.cpp 서버 주소 (scripts/ocr_bench/start_surya_server.sh·.bat, 예: http://127.0.0.1:8112/v1)
    ocr_base_url: str = ""
    # 서버를 띄울 때 준 --alias 값
    ocr_model: str = "datalab-to/surya-ocr-2.5"
    # 사진 한 장 최대 대기 시간(초). CPU에서 한 장에 1분 안팎 걸린다
    ocr_timeout_seconds: float = 300

    # llama.cpp llama-server 라우터 주소 (포트 하나, scripts/start_llm.sh)
    llm_base_url: str
    # 요청의 "model" 값 = scripts/llm-models.ini의 섹션 이름. 이 값에 따라 라우터가 모델을 교체한다
    chat_model: str
    embed_model: str
    # 백엔드가 켜질 때 기본 2개(EMBED_MODEL·CHAT_MODEL) 말고도 미리 받아 둘 채팅 모델 (쉼표로 여럿, 비우면 안 받음).
    # 화면에서 처음 고른 모델은 받는 동안(몇 분) 질문이 시간 초과로 실패해서, 팀이 같이 쓰는 모델은 미리 받는다
    llm_preload_extra: str = "medgemma2"

    # 사용자·복약·세션폐기·OCR기록 저장소: true면 메모리, false면 PostgreSQL (약 데이터는 위 MOCK_DRUG_DB)
    use_mock_db: bool = True
    embedding_dim: int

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
    # 식약처 e약은요(의약품개요정보) 목록 조회 주소 — 적재(scripts/ingest_e_drug.py)와 채팅 약 설명서 조회 1단계(일반의약품)가 같이 쓴다
    e_drug_api_url: str = "https://apis.data.go.kr/1471000/DrbEasyDrugInfoService/getDrbEasyDrugList"
    # 식약처 의약품 제품 허가정보 상세 — 채팅 약 설명서 조회 2단계 (전문의약품 포함). 비우면 건너뛴다
    drug_permit_api_url: str = "https://apis.data.go.kr/1471000/DrugPrdtPrmsnInfoService08/getDrugPrdtPrmsnDtlInq08"
    # 식약처 DUR 품목정보 (서비스 주소, 인증키는 data.go.kr에서 따로 받은 키)
    dur_api_url: str = ""
    dur_api_key: str = ""
    # 농림축산검역본부 동물의약품 허가 현황 (odcloud). 경로를 비우면 3037261의 2019-09-30 자료
    animal_api_url: str = ""
    animal_api_path: str = ""
    animal_api_key: str = ""

    # 로그인 토큰(JWT) 서명 키. 실제 비밀값이므로 기본값을 두지 않는다
    jwt_secret_key: str

    # 로그인 토큰 유효 시간(분). 매 요청 슬라이딩 갱신된다
    jwt_expire_minutes: int = 60

    # 세션 절대 수명(시간). 갱신과 무관하게 최초 로그인부터 이 시간이 지나면 재로그인 필요
    jwt_absolute_lifetime_hours: int = 24

    # 외부 호출 타임아웃(초)
    request_timeout_seconds: float
    # 식약처 약 설명서 조회 타임아웃(초). 공공데이터포털은 보통 1초 안에 답하지만 느릴 때는 20~30초 걸린다
    drug_label_timeout_seconds: float = 30.0

    log_level: str = "INFO"

    # 확장 기능: 식물용 약 정보 (기본 비활성화)
    enable_plant: bool = False

    def is_mock(self, part: str) -> bool:
        """part("llm", "embedding", "drug_db", "web", "ocr")의 mock 여부. 따로 정하지 않았으면 USE_MOCK을 따른다.

        임베딩은 따로 정하지 않았으면 MOCK_LLM을 먼저 따른다 (채팅과 같은 llama.cpp 라우터).
        """
        value = getattr(self, f"mock_{part}")
        if value is None and part == "embedding":
            value = self.mock_llm
        return self.use_mock if value is None else value


@lru_cache
def get_settings() -> Settings:
    """설정 객체를 한 번만 만들어 재사용한다."""
    return Settings()
