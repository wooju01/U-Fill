"""환경 설정. 모든 설정값은 .env(또는 환경 변수)에서 읽는다. 코드에 기본 접속 정보를 두지 않는다."""

import sys
from functools import lru_cache
from pathlib import Path
from typing import Literal

from pydantic import AliasChoices, Field, ValidationError
from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    # env_ignore_empty: `MOCK_LLM=`처럼 값이 비어 있으면 없는 것으로 보고 기본값을 쓴다
    # populate_by_name: 별칭(MOCK_LLM/USE_MOCK_LLM)이 있는 필드도 Settings(mock_llm=...)로 만들 수 있게 (테스트)
    model_config = SettingsConfigDict(
        env_file=".env", env_file_encoding="utf-8", extra="ignore", env_ignore_empty=True, populate_by_name=True
    )

    # DB 접속 문자열 (필수)
    database_url: str

    # 채팅 답변 최대 토큰 수
    chat_max_tokens: int = 512

    # 부분별 mock 전환 (is_mock(part)로 읽는다). 기본은 실제로 동작하고, true로 적은 부분만 mock.
    # 예전의 전체 전환 USE_MOCK은 없앰 — .env에 남아 있어도 무시된다. 테스트는 conftest가 모두 true로 고정한다.
    # 예전 이름 USE_MOCK_LLM·USE_MOCK_WEB도 그대로 읽는다 (브랜치를 합치기 전 .env가 깨지지 않게)
    mock_llm: bool = Field(default=False, validation_alias=AliasChoices("MOCK_LLM", "USE_MOCK_LLM", "mock_llm"))
    # 임베딩. 비우면 MOCK_LLM을 따른다 (채팅과 같은 llama.cpp 라우터 서버라서)
    mock_embedding: bool | None = None
    mock_drug_db: bool = False  # 약 데이터(F02·F03·F06, 채팅·조합 경고의 약)를 DB에서 읽을지
    # 채팅 외부 보충 조회(식약처 약 설명서 + 백과사전 MCP 서버)
    mock_web: bool = Field(default=False, validation_alias=AliasChoices("MOCK_WEB", "USE_MOCK_WEB", "mock_web"))
    # 사진 OCR(약 봉투 분석 F05·채팅 사진 첨부). false면 8080 라우터의 Surya 2.5로 읽는다
    mock_ocr: bool = False
    # 알약 사진 읽기. false면 8080 라우터의 Qwen3.5-4B(qwen35)가 모양·색·제형·분할선과 각인을 읽는다
    mock_vision: bool = False
    # 약국검색(F13). true면 늘 예시 약국. false여도 키가 없거나 활용신청 전이면 예시 약국으로 대신한다
    mock_pharmacy: bool = False

    # Surya 2.5 주소. 비우면 라우터(LLM_BASE_URL)를 쓴다 (Surya가 8080에 함께 있음).
    # 따로 띄운 단독 서버(예전 8112 방식, scripts/ocr_bench/start_surya_server.sh·.bat)를 쓸 때만 적는다
    ocr_base_url: str = ""
    # 라우터 프리셋의 alias 값 (models.jsonc의 surya 묶음과 같아야 백엔드가 받아들임)
    ocr_model: str = "datalab-to/surya-ocr-2.5"
    # 사진 한 장 최대 대기 시간(초). CPU에서 한 장에 1분 안팎 걸린다
    ocr_timeout_seconds: float = 300

    # 알약 사진 읽기 모델 (models.jsonc의 묶음 이름). 주소를 비우면 라우터(LLM_BASE_URL)
    vision_base_url: str = ""
    # 겉모습(모양·색·제형·분할선)과 각인을 함께 읽는 모델
    vision_model: str = "qwen35"
    # 사진 한 장 최대 대기 시간(초). M1 GPU에서 6~11초지만, 처음엔 모델을 받거나 채팅 답이 끝나기를 기다릴 수 있다
    vision_timeout_seconds: float = 300

    # DB 커넥션 풀 (SQLAlchemy 기본값과 같음). 사진 초기 상한 계산에도 쓴다.
    db_pool_size: int = 5
    db_max_overflow: int = 10
    # 사진 동시 처리 시작 상한. 비우면 풀 크기 ÷ 사진당 세션 수로 계산한다.
    photo_initial_concurrent: int | None = None
    # 사진 적응 하한
    photo_min_concurrent: int = 1
    # 사진 적응 상한
    photo_max_concurrent: int = 8
    # 거짓이면 시작 상한에 고정 (킬 스위치)
    photo_adaptive: bool = True
    # 사진 대기 상한 (실행+대기 합 기준)
    photo_queue_max: int = 32
    # 사진 자리 기다림 한도(초)
    photo_queue_timeout_seconds: float = 60.0

    # llama.cpp llama-server 라우터 주소 (포트 하나, scripts/start_llm.sh)
    # 쓸 모델(기본 채팅·임베딩·미리 받기)은 models.jsonc(저장소 맨 위)에 있다
    llm_base_url: str

    # 사용자·복약·세션폐기·OCR기록 저장소: true면 메모리, false면 PostgreSQL (약 데이터는 위 MOCK_DRUG_DB)
    use_mock_db: bool = True
    embedding_dim: int

    # 백과사전 검색 구현: naver(네이버 지식백과)·wikipedia(한국어 위키백과)·searxng(자체 검색)
    web_search_provider: Literal["naver", "wikipedia", "searxng"] = "wikipedia"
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
    # 자체 SearXNG 주소 (mymac 127.0.0.1:8888 네이티브 설치, 키 없음)
    searxng_url: str = "http://127.0.0.1:8888"
    # SearXNG 한 번 호출 대기 시간(초)
    searxng_timeout_seconds: float = 10.0

    # 공공데이터포털 API 키 (mock 모드에서는 비어 있어도 됨)
    data_go_kr_api_key: str = ""
    # 식약처 e약은요(의약품개요정보) 목록 조회 주소 — 적재(scripts/ingest_e_drug.py)와 채팅 약 설명서 조회 1단계(일반의약품)가 같이 쓴다
    e_drug_api_url: str = "https://apis.data.go.kr/1471000/DrbEasyDrugInfoService/getDrbEasyDrugList"
    # 식약처 의약품 제품 허가정보 상세 — 채팅 약 설명서 조회 2단계 (전문의약품 포함). 비우면 건너뛴다
    drug_permit_api_url: str = "https://apis.data.go.kr/1471000/DrugPrdtPrmsnInfoService08/getDrugPrdtPrmsnDtlInq08"
    # 식약처 DUR 품목정보 (서비스 주소, 인증키는 data.go.kr에서 따로 받은 키)
    dur_api_url: str = ""
    dur_api_key: str = ""
    # 식약처 DUR 성분정보 (내 정보 '복용 주의'의 하루 최대 용량·최대 투여기간 기준, 인증키는 DUR_API_KEY)
    dur_ingredient_api_url: str = "https://apis.data.go.kr/1471000/DURIrdntInfoService03"
    # 식약처 의약품 낱알식별 정보 (알약 사진으로 약 찾기). 키는 따로 활용신청한 키
    pill_id_api_url: str = "https://apis.data.go.kr/1471000/MdcinGrnIdntfcInfoService03"
    pill_id_api_key: str = ""
    # 농림축산검역본부 동물의약품 허가 현황 (odcloud). 경로를 비우면 3037261의 2019-09-30 자료
    animal_api_url: str = ""
    animal_api_path: str = ""
    animal_api_key: str = ""

    # 국립중앙의료원 전국 약국 정보 (공공데이터포털 15000576) — 약국 MCP 서버가 쓴다. 키를 비우면 DATA_GO_KR_API_KEY를 쓴다
    pharmacy_api_key: str = ""
    pharmacy_api_url: str = "https://apis.data.go.kr/B552657/ErmctInsttInfoInqireService"
    pharmacy_timeout_seconds: float = 20.0  # 병원 조회도 같이 쓴다
    # 국립중앙의료원 전국 병·의원 찾기 (공공데이터포털 15000736, 활용신청은 약국과 따로). 키를 비우면 위 약국 키를 쓴다
    hospital_api_key: str = ""
    hospital_api_url: str = "https://apis.data.go.kr/B552657/HsptlAsembySearchService"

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

    # (시험, 2026-12-29) 질문 정리에 학습한 LoRA 어댑터를 쓴다. llama 서버가 채팅 모델에 어댑터를 꺼 둔 채로 올려 둬야 한다
    # (models.local.jsonc의 server.options에 lora·lora-init-without-apply). 켜면 질문 정리 요청에만 어댑터를 켜고 생각은 0.
    # 어댑터가 없는 서버에서 켜면 질문 정리 요청이 오류가 난다
    question_plan_lora: bool = False

    log_level: str = "INFO"

    # 확장 기능: 식물용 약 정보 (기본 비활성화)
    enable_plant: bool = False

    def is_mock(self, part: str) -> bool:
        """part("llm", "embedding", "drug_db", "web", "ocr", "pharmacy", "vision")의 mock 여부. 적지 않으면 실제(False).

        임베딩은 따로 정하지 않았으면 MOCK_LLM을 따른다 (채팅과 같은 llama.cpp 라우터).
        """
        value = getattr(self, f"mock_{part}")
        if value is None and part == "embedding":
            value = self.mock_llm
        return bool(value)

    def mock_parts(self) -> list[str]:
        """지금 mock으로 도는 부분 이름 (health 응답·화면 표시용)."""
        return [part for part in MOCK_PARTS if self.is_mock(part)]


# 부분별 mock 전환이 있는 부분 (MOCK_<이름>)
MOCK_PARTS = ("llm", "embedding", "drug_db", "web", "ocr", "pharmacy", "vision")


@lru_cache
def get_settings() -> Settings:
    """설정 객체를 한 번만 만들어 재사용한다. .env가 없어 필수값이 비면 복사 방법을 알려주고 그대로 실패한다."""
    try:
        return Settings()
    except ValidationError:
        if not Path(".env").exists():
            sys.exit(
                "종료: backend/.env 파일이 없습니다. "
                "backend/.env.example을 복사해 backend/.env로 만들고 값을 채우세요 "
                "(Windows: copy .env.example .env)"
            )
        raise
