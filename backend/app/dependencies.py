"""FastAPI 의존성: 부분별 mock 설정(MOCK_*)에 맞는 프로바이더와 저장소를 골라 라우터에 넘긴다."""

import logging
import re
import threading
import time
from collections.abc import Callable, Iterator
from contextlib import AbstractContextManager, contextmanager
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, as_completed
from concurrent.futures import TimeoutError as FuturesTimeout
from concurrent.futures import wait as wait_futures
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone

from fastapi import BackgroundTasks, Depends, Response
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from sqlalchemy.orm import Session

from app.core.config import Settings, get_settings
from app.core.exceptions import AppError
from app.core.security import create_access_token, decode_access_token
from app.db.database import check_db_connection, get_sessionmaker
from app.prompts import ChatPrompts, prompts_for
from app.prompts.loader import model_defaults
from app.providers import factory
from app.providers.drug_label.base import CancelledPermit, DrugLabel, DrugLabelProvider, PermitReport
from app.providers.drug_label.mfds import PERMIT_SOURCE
from app.providers.drug_safety.base import DrugSafetyProvider
from app.repositories.drug_safety import SqlDrugSafetyLookups
from app.services.drug_safety_store import StoredDrugSafety
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.ocr.base import OCRProvider
from app.providers.pharmacy.base import PharmacyFinder
from app.providers.pharmacy.mcp_client import PharmacyCache
from app.providers.public_data.animal_csv import LISTED as ANIMAL_LISTED
from app.providers.public_data.animal_csv import SOURCE as ANIMAL_SOURCE
from app.providers.public_data.animal_csv import UNLISTED as ANIMAL_UNLISTED
from app.providers.public_data.base import PublicDataClient
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.providers.public_data.e_drug import SOURCE as E_DRUG_SOURCE
from app.providers.public_data.mock import MOCK_DRUGS, MockPublicDataClient
from app.providers.web_search.base import WebSearchProvider
from app.rag.retriever import MockRetriever, PgVectorRetriever, Retriever
from app.repositories.care_visits import (
    CareVisitsRepository,
    InMemoryCareVisitsRepository,
    SqlCareVisitsRepository,
)
from app.repositories.analysis_photos import (
    AnalysisPhotosRepository,
    InMemoryAnalysisPhotosRepository,
    SqlAnalysisPhotosRepository,
)
from app.repositories.chat_history import ChatHistoryRepository, InMemoryChatHistoryRepository, SqlChatHistoryRepository
from app.repositories.consents import (
    ConsentFormsRepository,
    ConsentsRepository,
    InMemoryConsentFormsRepository,
    InMemoryConsentsRepository,
    SqlConsentFormsRepository,
    SqlConsentsRepository,
)
from app.repositories.date_memos import (
    DateMemosRepository,
    InMemoryDateMemosRepository,
    SqlDateMemosRepository,
)
from app.repositories.drugs import DrugsRepository, SqlDrugsRepository, compact_name
from app.repositories.medications import InMemoryMedicationsRepository, MedicationsRepository, SqlMedicationsRepository
from app.repositories.ocr_jobs import InMemoryOcrJobsRepository, OcrJobsRepository, SqlOcrJobsRepository
from app.repositories.sessions import InMemorySessionsRepository, SessionsRepository, SqlSessionsRepository
from app.repositories.users import InMemoryUsersRepository, SqlUsersRepository, UsersRepository
from app.schemas.auth import UserPublic
from app.schemas.search import SearchHit
from app.services.chat_jobs import ChatJobs
from app.services import drug_loader
from app.services.ocr import is_blank_match, is_front_match
from app.services.interactions import DurLookups
from app.services.search import LATE, ApiResult

# 약국·병원 조회 결과를 잠깐 기억 (F13, 서버 메모리)
_pharmacy_cache = PharmacyCache()

# mock 저장소 (서버 재시작 시 초기화)
_care_visits_memory = InMemoryCareVisitsRepository()
_consents_memory = InMemoryConsentsRepository()
_analysis_photos_memory = InMemoryAnalysisPhotosRepository()
_consent_forms_memory = InMemoryConsentFormsRepository()
_date_memos_memory = InMemoryDateMemosRepository()
_medications_memory = InMemoryMedicationsRepository()
_ocr_jobs_memory = InMemoryOcrJobsRepository()
_users_memory = InMemoryUsersRepository()
_sessions_memory = InMemorySessionsRepository()
_chat_history_memory = InMemoryChatHistoryRepository()

# Authorization: Bearer <토큰> 헤더를 읽는다 (없어도 오류를 내지 않고 None 반환)
_bearer_scheme = HTTPBearer(auto_error=False)


# ---------- 외부 연동 ----------

def llm_dep(settings: Settings = Depends(get_settings)) -> LLMProvider:
    return factory.make_llm(settings)


def chat_model_parts(settings: Settings, model: str | None = None) -> tuple[LLMProvider, ChatPrompts]:
    """채팅 모델 하나의 AI 연결과 프롬프트 묶음. model을 비우면 models.jsonc의 기본 채팅 모델.

    프롬프트가 등록되지 않은 모델은 다른 모델용 프롬프트를 쓰지 않고 오류를 낸다.
    """
    name = model or model_defaults()[0]
    prompts = prompts_for(name)
    if prompts is None:
        if model:  # 화면에서 고른 모델
            raise AppError("MODEL_NOT_FOUND", f"고를 수 없는 채팅 모델이에요: {model}", 422)
        raise AppError(
            "PROMPTS_NOT_FOUND",
            f"채팅 모델 '{name}'에 맞춘 프롬프트가 없어요. models.jsonc(저장소 맨 위)에 묶음을 더하세요.",
            500,
        )
    return factory.make_llm(settings, name), prompts


def prompts_dep(settings: Settings = Depends(get_settings)) -> ChatPrompts:
    """CHAT_MODEL에 맞춘 프롬프트 묶음. 없으면 다른 모델용 프롬프트를 쓰지 않고 오류를 낸다."""
    return chat_model_parts(settings)[1]


def embedding_dep(settings: Settings = Depends(get_settings)) -> EmbeddingProvider:
    return factory.make_embedding(settings)


def ocr_dep(settings: Settings = Depends(get_settings)) -> OCRProvider:
    return factory.make_ocr(settings)


def envelope_ocr_dep(settings: Settings = Depends(get_settings)) -> OCRProvider:
    return factory.make_envelope_ocr(settings)


def public_data_dep(settings: Settings = Depends(get_settings)) -> PublicDataClient:
    return factory.make_public_data(settings)


def pharmacy_finder_dep(settings: Settings = Depends(get_settings)) -> PharmacyFinder:
    return factory.make_pharmacy_finder(settings, _pharmacy_cache)


def hospital_finder_dep(settings: Settings = Depends(get_settings)) -> PharmacyFinder:
    return factory.make_pharmacy_finder(settings, _pharmacy_cache, "hospital")


def web_search_dep(settings: Settings = Depends(get_settings)) -> WebSearchProvider:
    return factory.make_web_search(settings)


def drug_label_dep(settings: Settings = Depends(get_settings)) -> DrugLabelProvider:
    return factory.make_drug_label(settings)


# ---------- DB · 저장소 ----------

def db_session_dep() -> Iterator[Session]:
    """요청마다 DB 세션 하나. mock 모드에서는 쓰지 않는다."""
    session = get_sessionmaker()()
    try:
        yield session
    finally:
        session.close()


def drugs_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[DrugsRepository]:
    """사람 약(F02)·동물용 약(F03) 목록·상세, 음식 주의(F10). MOCK_DRUG_DB=false면 DB(적재 데이터)에서 읽는다."""
    if settings.is_mock("drug_db"):
        yield MockPublicDataClient()
    else:
        yield from (SqlDrugsRepository(s) for s in db_session_dep())


def retriever_dep(settings: Settings = Depends(get_settings)) -> Iterator[Retriever]:
    """통합 검색(F06). MOCK_DRUG_DB=false면 pgvector로 찾는다."""
    if settings.is_mock("drug_db"):
        yield MockRetriever(MOCK_DRUGS)
    else:
        yield from (PgVectorRetriever(s) for s in db_session_dep())


# 공공 API에서 최근에 찾아본 (종류, 제품명) → 찾은 시각. 같은 검색을 짧은 시간에 되풀이해 API를 두드리지 않게
_looked_up: dict[tuple[str, str], float] = {}
LOOKUP_TTL_SECONDS = 600


# 전문/일반 구분을 허가정보·DUR 둘 다에서 못 찾은 품목기준코드 → 찾아본 시각. 같은 약을 하루 안에 다시 묻지 않는다
_etc_otc_missed: dict[str, float] = {}
ETC_OTC_RETRY_SECONDS = 24 * 3600


def fill_etc_otc_in_background(codes: list[str], settings: Settings) -> None:
    """방금 저장한 사람 약 중 전문/일반 구분이 빈 약을 식약처 허가정보 → DUR로 채운다 (2026-12-29 사용자 결정).

    e약은요에는 이 칸이 없어 e약은요로만 저장된 약이 비어 있었다. 둘 다에 없으면 짐작해 넣지 않고 비워 둔다.
    이미 저장돼 있던 약은 scripts/backfill_etc_otc로 채운다. 실패해도 저장된 약은 그대로다."""
    if not codes or settings.is_mock("drug_db"):
        return
    label = factory.make_drug_label(settings)
    if not hasattr(label, "etc_otc_of"):  # 식약처 설명서가 mock
        return
    now = time.monotonic()
    for code, at in list(_etc_otc_missed.items()):
        if now - at > ETC_OTC_RETRY_SECONDS:
            _etc_otc_missed.pop(code, None)
    codes = [c for c in dict.fromkeys(codes) if c and c not in _etc_otc_missed]
    if not codes:
        return
    try:
        with get_sessionmaker()() as session:
            repo = SqlDrugsRepository(session)
            codes = repo.missing_etc_otc_among(codes)  # 저장할 때 다른 출처가 이미 채운 약은 빼고
            if not codes:
                return
            with ThreadPoolExecutor(max_workers=min(4, len(codes))) as pool:
                values = list(pool.map(label.etc_otc_of, codes))
            filled = 0
            for code, value in zip(codes, values):
                if value:
                    filled += repo.set_etc_otc_by_code(code, value)
                else:
                    _etc_otc_missed[code] = time.monotonic()
            logging.getLogger(__name__).info("전문/일반 채움 %d · 못 찾음 %d", filled, len(codes) - filled)
    except Exception as error:
        _warn_failure("전문/일반 구분 채우기 실패", error)


def _empty_etc_otc(new) -> list[str]:
    """새로 저장한 (약, API) 중 사람 약이고 전문/일반 구분이 없는 것의 품목기준코드."""
    return [d.item_code for d, na in new if na.kind == "human" and d.item_code and not d.etc_otc]


def _embed_in_background(drugs, settings: Settings) -> None:
    """요청이 끝난 뒤 새로 받은 약을 임베딩한다. 실패해도 일괄 적재 스크립트가 나중에 채운다."""
    fill_etc_otc_in_background(_empty_etc_otc(drugs), settings)
    try:
        with get_sessionmaker()() as session:
            drug_loader.embed_and_save(drugs, factory.make_embedding(settings), SqlDrugsRepository(session))
    except Exception:
        logging.getLogger(__name__).exception("백그라운드 임베딩 실패")


def _complete_in_background(drugs, name: str, settings: Settings) -> None:
    """스트리밍 검색 뒤: 빠른 조회로 넣은 약의 전체 정보를 받아 채우고 임베딩한다."""
    fill_etc_otc_in_background(_empty_etc_otc(drugs), settings)
    try:
        with get_sessionmaker()() as session:
            drug_loader.complete_and_embed(
                drugs, name, factory.make_embedding(settings), SqlDrugsRepository(session), STREAM_FETCH_LIMIT,
                before_each=_chat_jobs.wait_idle,
            )
    except Exception as error:
        _warn_failure("백그라운드 정보 채우기·임베딩 실패", error)


def save_chat_labels_in_background(labels: list, settings: Settings) -> None:
    """채팅 응답 뒤: 채팅이 식약처에서 찾은 설명서를 우리 약 데이터에 넣고 임베딩한다.

    저장을 먼저 커밋하므로 임베딩이 실패해도 다음 질문의 '우리 약 검색'(제품명)에는 나온다.
    임베딩은 약마다 돌고 있는 답변이 끝나기를 기다린 뒤 한다 (모델을 하나만 올리는 llama 서버에서
    답변과 임베딩이 겹치면 두 모델을 번갈아 올리느라 답변이 시간 초과로 실패했음).
    """
    if not labels or settings.is_mock("drug_db"):
        return
    log = logging.getLogger(__name__)
    try:
        with get_sessionmaker()() as session:
            repo = SqlDrugsRepository(session)
            saved = drug_loader.save_labels(labels, repo)
            if saved:
                log.info("채팅 식약처 설명서 저장: %d건", len(saved))
                fill_etc_otc_in_background([f.item_code for f, _ in saved if not f.etc_otc], settings)
                drug_loader.embed_labels(saved, factory.make_embedding(settings), repo, before_each=_chat_jobs.wait_idle)
    except Exception:
        log.exception("채팅 식약처 설명서 저장·임베딩 실패")


def make_ingredient_saver(settings: Settings):
    """채팅 증상 카드가 식약처에서 받은 성분을 저장하는 함수 (품목기준코드, 성분). 부를 때마다 DB 세션을 따로 연다.

    답 작업의 세션과 따로 두어, 답이 끝난 뒤 늦게 도착한 조회도 저장할 수 있다. mock DB면 None."""
    if settings.is_mock("drug_db"):
        return None
    log = logging.getLogger(__name__)

    def save(item_code: str, names: list[str]) -> None:
        try:
            with get_sessionmaker()() as session:
                if not SqlDrugsRepository(session).set_ingredients_by_code(item_code, names):
                    log.info("증상 카드 성분: 아직 저장되지 않은 약이라 성분을 넣지 못함")
        except Exception:
            log.exception("증상 카드 성분 저장 실패")

    return save


# 늦은 공공 API 응답을 뒤에서 기다리는 최대 시간(초)
LATE_API_WAIT = 120
# 스트리밍 검색에서 API를 한 번 부를 때의 최대 시간(초). 다시 시도까지 두 번이 LATE_API_WAIT 안에 끝나야 한다 (실측: 응답 1~50초)
STREAM_CALL_TIMEOUT = 50


def _warn_failure(what: str, error: Exception) -> None:
    """실패를 로그에 남긴다. 외부 API 오류·시간 초과는 한 줄로, 그 밖(코드·DB 오류)은 찾을 수 있게 traceback까지."""
    log = logging.getLogger(__name__)
    if isinstance(error, AppError):
        log.warning("%s (%s)", what, error.message)
    elif isinstance(error, FuturesTimeout):
        log.warning("%s (시간 초과)", what)
    else:
        log.warning(what, exc_info=error)


def _save_late_in_background(future, na, name: str, settings: Settings) -> None:
    """스트리밍 검색에서 시간 안에 못 온 API 응답을 끝까지(한 번 더 시도하는 것까지) 기다려 저장하고 임베딩한다."""
    try:
        fetched = future.result(timeout=LATE_API_WAIT)
        with get_sessionmaker()() as session:
            repo = SqlDrugsRepository(session)
            shown, new = drug_loader.save_fetched(na, fetched, repo)
            _remember_stream(na.source, name, [_to_hit(d, i, na.kind, na.source) for d, i in shown])
            if new:
                fill_etc_otc_in_background(_empty_etc_otc(new), settings)
                drug_loader.complete_and_embed(
                    new, name, factory.make_embedding(settings), repo, STREAM_FETCH_LIMIT, before_each=_chat_jobs.wait_idle
                )
        logging.getLogger(__name__).info("늦은 API 응답 저장: %s %d건", na.source, len(shown))
    except Exception as error:
        _warn_failure(f"늦은 API 응답을 받지 못함: {na.source}", error)


def _name_apis(settings: Settings, stream: bool = False) -> dict[str, list[drug_loader.NameApi]]:
    """종류별로 제품명을 실시간 조회할 API (설정이 있는 것만).

    stream: 스트리밍 검색용. 한 번 부르는 시간을 STREAM_CALL_TIMEOUT으로 줄이고 클라이언트 안의 다시 시도를 끈다
    (다시 시도는 quick_search_with_retry가 한 번만).
    """
    call_timeout = min(settings.request_timeout_seconds, STREAM_CALL_TIMEOUT) if stream else settings.request_timeout_seconds
    short = settings.model_copy(update={"request_timeout_seconds": call_timeout})
    apis: dict[str, list[drug_loader.NameApi]] = {"human": [], "animal": []}
    if settings.e_drug_api_url and settings.data_go_kr_api_key:
        apis["human"].append(drug_loader.NameApi(factory.make_e_drug_client(short), E_DRUG_SOURCE, "human"))
    if settings.dur_api_url and settings.dur_api_key:
        dur = factory.make_dur_client(settings)
        # 스트리밍 검색은 목록만 먼저 보여 주고(빠름), 유형별 상세는 백그라운드에서 받아 채운다
        listing = factory.make_dur_client_once(settings, call_timeout) if stream else dur
        apis["human"].append(drug_loader.NameApi(dur, DUR_SOURCE, "human", quick=listing.quick()))
    if settings.animal_api_url and settings.animal_api_key:
        client = factory.make_animal_client(short, retries=0) if stream else factory.make_animal_client(settings)
        # 최신 자료(15112723)가 아니면, DB(2023 목록)에 없던 약은 '2023 허가 목록에 없음'(허가 취소 가능성)으로 적어 넣는다
        status = ANIMAL_LISTED if client.is_latest else ANIMAL_UNLISTED
        apis["animal"].append(drug_loader.NameApi(client, ANIMAL_SOURCE, "animal", new_drug_status=status))
    return apis


def _permit_apis(
    settings: Settings, cancelled: dict[str, list[CancelledPermit]] | None = None
) -> list[drug_loader.NameApi]:
    """의약품 제품 허가정보 API (설정이 없으면 빈 목록). 허가된 약이 모두 있고 설명서 전문을 준다.

    cancelled를 주면 검색어마다 허가가 끝난 약을 거기에 적는다 (약 봉투의 취하 안내용).
    """
    if not (settings.drug_permit_api_url and settings.data_go_kr_api_key):
        return []
    client = factory.make_permit_search(settings)

    def search_permit(name: str, limit: int) -> list[DrugLabel]:
        found = client.search_permit(name, limit)
        if found is None:  # '없는 약'과 구분되게 실패로 알린다
            raise AppError("PUBLIC_API_ERROR", "허가정보 조회 실패", 502)
        if cancelled is not None:
            cancelled[name] = found.cancelled
        return found.labels

    return [drug_loader.NameApi(drug_loader.LabelNameSearch(search_permit), PERMIT_SOURCE, "human")]


# 약 봉투 분석에서 공공 API를 기다리는 최대 시간(초). 넘으면 그 API는 '찾지 못함'으로 본다 (사용자 결정)
# 10초 → 30초 → 60초 (실측: 허가정보 한 번이 7~20초 넘게 걸리고, 세 곳을 차례로 물어 30초로도 모자람)
ENVELOPE_API_WAIT = 60
# 앞 조회가 끝나고 이만큼 지났으면(사진을 크게 다시 읽고 온 조회) 기다리는 시간을 새로 잰다
ENVELOPE_WAIT_RESET = 10
# 약 봉투 검색어 하나당 API에서 받을 최대 건수 (짧은 검색어는 결과가 많음)
ENVELOPE_FETCH_LIMIT = 30
# 앞글자('동광')로 찾을 때는 같은 글자로 시작하는 약이 많아 더 받는다 (저장은 읽은 이름과 닮은 약만)
ENVELOPE_FRONT_LIMIT = 100
# 흐린 글자를 빈칸으로 둔 이름('푸○정')은 또렷한 한두 글자로 찾아 결과가 많다 (실측: '푸' 440건, 4초. 저장은 모양이 맞는 약만)
ENVELOPE_BLANK_LIMIT = 500


def _near_match(read: str | re.Pattern[str], term: str, product: str) -> bool:
    return is_blank_match(read, product) if isinstance(read, re.Pattern) else is_front_match(read, term, product)


def envelope_lookup_dep(
    background: BackgroundTasks, settings: Settings = Depends(get_settings)
) -> Iterator[Callable[[list[str]], None] | None]:
    """약 봉투에서 읽은 이름이 우리 약 데이터에 없을 때, 검색어들을 공공 API에서 찾아 저장하는 함수.
    검색어마다 의약품 제품 허가정보 → DUR → e약은요 순서로, 앞에서 못 찾았거나 조회가 실패했을 때만 다음을 부른다
    (사용자 결정, 검색어끼리는 동시에). 실측: '엑손SR정'은 허가정보에만 있음.

    한 사진에서 여러 번 불러도(못 찾으면 앞·뒤 한 글자 뺀 검색어로 한 번 더) 합쳐서 최대 ENVELOPE_API_WAIT초만
    기다리고(사용자 결정), 늦은 응답은 버린다. 새로 넣은 약의 상세 채우기·임베딩은 응답 뒤
    백그라운드로 한다(임베딩이 mock이면 하지 않음 — 가짜 벡터를 넣지 않게. 일괄 적재 스크립트가 나중에 채움).
    mock 모드거나 사람 약 API 설정이 없으면 None.
    조회 함수의 report에는 허가가 끝난 약(저장하지 않음)과 허가정보가 제때 답한 검색어가 쌓인다 (사용자 결정: 취하·확인 실패 안내).
    """
    cancelled: dict[str, list[CancelledPermit]] = {}  # 검색어마다 허가가 끝난 약 (제때 온 답만 report로 옮긴다)
    permit_apis = _permit_apis(settings, cancelled)
    report = PermitReport() if permit_apis else None
    # 허가정보 → DUR → e약은요
    apis = [*permit_apis, *sorted(_name_apis(settings)["human"], key=lambda na: na.source != DUR_SOURCE)]
    if settings.is_mock("drug_db") or not apis:
        yield None
        return
    for session in db_session_dep():
        deadline: list[float] = []  # 첫 조회부터 잰 마감 시각
        last_end: list[float] = [0.0]  # 마지막 조회가 끝난 시각

        def lookup(terms: list[str], near: dict[str, list] | None = None) -> None:
            """near는 {앞글자: [읽은 이름 또는 빈칸 모양]} — 그 검색어로 찾은 약은 이름이 닮았거나 모양이 맞는 것만 저장한다."""
            near = near or {}
            # 사진을 크게 다시 읽고 온 조회(그 사이 오래 지남)는 새로 잰다 — 아니면 마감이 지나 하나도 찾지 못한다
            if not deadline or time.monotonic() - last_end[0] > ENVELOPE_WAIT_RESET:
                deadline[:] = [time.monotonic() + ENVELOPE_API_WAIT]
            wait = deadline[0] - time.monotonic()
            if not terms:
                return
            if wait <= 0:
                if report:
                    report.timed_out = True
                return
            log = logging.getLogger(__name__)
            pool = ThreadPoolExecutor(max_workers=max(1, len(terms)))
            repo = SqlDrugsRepository(session)
            futures: dict = {}  # 조회 중인 것 → (API 순서, 검색어)

            def ask(step: int, term: str) -> None:
                if step < len(apis):
                    limit = ENVELOPE_FRONT_LIMIT if term in near else ENVELOPE_FETCH_LIMIT
                    if any(isinstance(n, re.Pattern) for n in near.get(term, [])):
                        limit = ENVELOPE_BLANK_LIMIT
                    futures[pool.submit(drug_loader.quick_search, apis[step], term, limit)] = (step, term)

            def store(na: drug_loader.NameApi, term: str, fetched: list) -> bool:
                """찾은 약을 저장하고, 다음 API를 부르지 않아도 되는지(찾았는지) 알려 준다."""
                if term in near:
                    fetched = [d for d in fetched if any(_near_match(n, term, d.product_name) for n in near[term])]
                _, new = drug_loader.save_fetched(na, fetched, repo)
                ended = cancelled.get(term, []) if na.source == PERMIT_SOURCE else []
                if report and na.source == PERMIT_SOURCE:
                    report.answered.add(term)
                    report.cancelled += ended
                if new and not settings.is_mock("embedding"):
                    if term in near:  # 앞글자로 다시 찾으면 그 약이 안 나올 수 있어 제품명으로 채운다
                        for item in new:
                            background.add_task(_complete_in_background, [item], item[0].product_name, settings)
                    else:
                        background.add_task(_complete_in_background, new, term, settings)
                elif new:  # 임베딩이 mock이어도 전문/일반 구분은 채운다 (_complete_in_background가 하던 것)
                    background.add_task(fill_etc_otc_in_background, _empty_etc_otc(new), settings)
                # 허가가 끝난 바로 그 약을 찾았어도 다음으로 가지 않는다 (DUR에 남은 옛 정보로 '확인됨'이 되지 않게)
                return bool(fetched) or any(compact_name(c.product_name) == compact_name(term) for c in ended)

            try:
                for term in terms:
                    ask(0, term)
                while futures:
                    done, _ = wait_futures(futures, timeout=max(0, deadline[0] - time.monotonic()), return_when=FIRST_COMPLETED)
                    if not done:
                        log.info("약 봉투 공공 API 조회 시간 초과 (%d초)", ENVELOPE_API_WAIT)
                        if report:
                            report.timed_out = True
                        break
                    for future in done:
                        step, term = futures.pop(future)
                        try:
                            found = store(apis[step], term, future.result())
                        except Exception:
                            log.warning("약 봉투 공공 API 조회 실패: %s", apis[step].source, exc_info=True)
                            session.rollback()
                            found = False
                        if not found:
                            ask(step + 1, term)
            finally:
                last_end[0] = time.monotonic()
                pool.shutdown(wait=False, cancel_futures=True)

        lookup.report = report  # type: ignore[attr-defined]
        yield lookup


def name_loader_dep(
    background: BackgroundTasks, settings: Settings = Depends(get_settings)
) -> Iterator[Callable[[str, str | None], int] | None]:
    """통합 검색어를 공공 API(사람: e약은요·DUR, 동물: 검역본부)에서 실시간으로 찾아 새 약을 저장하는 함수.

    mock 모드거나 API 설정이 하나도 없으면 None.
    """
    apis = _name_apis(settings)
    if settings.is_mock("drug_db") or not any(apis.values()):
        yield None
        return
    for session in db_session_dep():

        def load(name: str, kind: str | None) -> int:
            if not drug_loader.looks_like_product_name(name):
                return 0
            targets = [kind] if kind in apis else list(apis)
            key = (kind or "all", name.strip().lower())
            now = time.monotonic()
            if now - _looked_up.get(key, -LOOKUP_TTL_SECONDS) < LOOKUP_TTL_SECONDS:
                return 0
            _looked_up[key] = now
            chosen = [na for k in targets for na in apis[k]]
            try:
                new = drug_loader.fetch_and_save_by_name(chosen, SqlDrugsRepository(session), name)
            except Exception:
                # API가 잠깐 안 되면 DB에 있는 결과만 보여 준다
                logging.getLogger(__name__).warning("공공 API 실시간 조회 실패: %s", name, exc_info=True)
                session.rollback()
                return 0
            if new:
                background.add_task(_embed_in_background, new, settings)
            return len(new)

        yield load


# 스트리밍 검색에서 API 하나당 받아 오는 최대 건수
STREAM_FETCH_LIMIT = 50
# 스트리밍 검색에서 API 응답을 기다리는 최대 시간(초). 넘으면 그 API는 건너뛴다
STREAM_API_TIMEOUT = 10
# 최근 스트리밍 검색에서 제때 응답한 API 결과 (출처, 검색어) → (시각, 결과). 실패·지연한 API는 다음 검색에서 다시 부른다
_stream_cache: dict[tuple[str, str], tuple[float, list[SearchHit]]] = {}


def _remember_stream(source: str, name: str, hits: list[SearchHit]) -> None:
    """API 하나의 결과를 잠깐 기억한다. 허가정보의 빈 결과는 '없음'과 '조회 실패'를 구분할 수 없어 기억하지 않는다."""
    if hits or source != PERMIT_SOURCE:
        _stream_cache[(source, name.strip().lower())] = (time.monotonic(), hits)


def _to_hit(d, drug_id: int, kind: str, source: str) -> SearchHit:
    """API에서 받은 약 → 화면에 보여 줄 검색 결과 (효능 항목이 있으면 그것을 미리보기로)."""
    section = next((s for s in d.sections if s.section_type == "효능"), d.sections[0] if d.sections else None)
    return SearchHit(
        drug_id=drug_id, kind=kind, product_name=d.product_name,
        section_type=section.section_type if section else "효능",
        snippet=(section.body if section else "")[:300], score=1.0, source=source, match="name",
        permit_status=d.permit_status,
    )


def api_search_dep(
    background: BackgroundTasks, settings: Settings = Depends(get_settings)
) -> Iterator[Callable[[str, str | None], Iterator[ApiResult]] | None]:
    """통합 검색 스트리밍용: 검색어를 공공 API에 실시간으로 찾아, API 응답이 올 때마다 (출처, 결과)를 돌려주는 함수.

    사람 약은 의약품 제품 허가정보를 먼저 부르고, 결과가 없을 때만(실패·지연 포함) e약은요·DUR을 찾는다
    (사용자 결정: 허가정보가 약 수도 내용도 가장 많음. 실측: '동광록시트로마이신정'은 허가정보에만 있음).
    DB에 없던 약은 바로 저장하고(임베딩 없이), 임베딩은 응답을 다 보낸 뒤 백그라운드로 한다.
    mock 모드거나 API 설정이 하나도 없으면 None (의미 검색만).
    """
    apis = _name_apis(settings, stream=True)
    permit_timeout = min(settings.drug_label_timeout_seconds, STREAM_CALL_TIMEOUT)
    permit_apis = _permit_apis(settings.model_copy(update={"drug_label_timeout_seconds": permit_timeout}))
    if settings.is_mock("drug_db") or not (any(apis.values()) or permit_apis):
        yield None
        return
    for session in db_session_dep():

        def search(
            name: str, kind: str | None, permit_only: bool = False
        ) -> Iterator[ApiResult]:
            if not drug_loader.looks_like_product_name(name):
                return
            kinds = [kind] if kind in apis else list(apis)
            seen: set[int] = set()
            if permit_only:  # 저장된 약 중 DUR 정보만 있는 약을 허가정보로 채울 때
                yield from call_apis(permit_apis, name, seen)
                return
            first = [na for k in kinds for na in (permit_apis if k == "human" else apis[k])]
            yield from call_apis(first, name, seen)
            if not seen and "human" in kinds:
                yield from call_apis(apis["human"], name, seen)

        def call_apis(
            chosen: list[drug_loader.NameApi], name: str, seen: set[int]
        ) -> Iterator[ApiResult]:
            word = name.strip().lower()
            # 같은 검색어를 최근에 제때 응답한 API는 그때 결과를 바로 보여 주고, 나머지 API만 부른다
            now = time.monotonic()
            pending = []
            for na in chosen:
                cached = _stream_cache.get((na.source, word))
                if cached and now - cached[0] < LOOKUP_TTL_SECONDS:
                    hits = [h for h in cached[1] if h.drug_id not in seen]
                    seen.update(h.drug_id for h in cached[1])
                    yield na.source, hits
                else:
                    pending.append(na)
            if not pending:
                return
            repo = SqlDrugsRepository(session)
            # API들을 동시에 부르고, 먼저 응답한 API부터 저장해 보여 준다. STREAM_API_TIMEOUT 안에 안 오면 건너뛴다.
            # 실패하면 그 안에서 한 번만 다시 부른다 (늦은 API는 뒤에서 이어서)
            pool = ThreadPoolExecutor(max_workers=len(pending))
            futures = {pool.submit(drug_loader.quick_search_with_retry, na, name, STREAM_FETCH_LIMIT): na for na in pending}
            try:
                for future in as_completed(futures, timeout=STREAM_API_TIMEOUT):
                    na = futures[future]
                    try:
                        shown, new = drug_loader.save_fetched(na, future.result(), repo)
                    except Exception as error:
                        # API 하나가 안 되면 건너뛰고 나머지 결과만 보여 준다
                        _warn_failure(f"공공 API 실시간 조회 실패: {na.source}", error)
                        session.rollback()
                        yield na.source, None
                        continue
                    if new:
                        background.add_task(_complete_in_background, new, name, settings)
                    all_hits = [_to_hit(d, i, na.kind, na.source) for d, i in shown]
                    _remember_stream(na.source, name, all_hits)
                    hits = [h for h in all_hits if h.drug_id not in seen]
                    seen.update(h.drug_id for h in all_hits)
                    yield na.source, hits
            except FuturesTimeout:
                for future, na in futures.items():
                    if not future.done():
                        # 화면은 기다리지 않고, 응답은 뒤에서 끝까지 받아 저장한다 (다음 검색·사람 약 탭에 나오게)
                        logging.getLogger(__name__).warning("공공 API 응답이 늦어 뒤에서 받음: %s", na.source)
                        background.add_task(_save_late_in_background, future, na, name, settings)
                        yield na.source, LATE
            finally:
                # 늦은 API를 기다리지 않는다 (요청은 뒤에서 끝나고 _save_late_in_background가 저장)
                pool.shutdown(wait=False, cancel_futures=True)

        yield search


def medications_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[MedicationsRepository]:
    if settings.use_mock_db:
        yield _medications_memory
    else:
        yield from (SqlMedicationsRepository(s) for s in db_session_dep())


def chat_history_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[ChatHistoryRepository]:
    """F07 대화 기록 (요청 안에서 쓰는 것). 답을 만드는 백그라운드 작업은 open_chat_history로 따로 연다."""
    yield from open_chat_history(settings)


def open_chat_history(settings: Settings) -> Iterator[ChatHistoryRepository]:
    """대화 기록 저장소를 연다. 요청이 끝난 뒤에도 도는 백그라운드 작업은 요청 세션을 쓸 수 없어 자기 세션을 연다.

    쓰는 법: `for repo in open_chat_history(settings): ...` (끝나면 세션을 닫는다)
    """
    if settings.use_mock_db:
        yield _chat_history_memory
    else:
        yield from (SqlChatHistoryRepository(s) for s in db_session_dep())


@dataclass
class ChatAnswerDb:
    """답변 작업(백그라운드 스레드)이 쓰는 저장소 묶음. 요청이 끝난 뒤에도 쓰므로 자기 DB 세션을 연다."""

    history: ChatHistoryRepository
    drugs: DrugsRepository
    retriever: Retriever
    my_meds: MedicationsRepository
    care_visits: CareVisitsRepository
    date_memos: DateMemosRepository


@contextmanager
def open_chat_answer_db(settings: Settings) -> Iterator[ChatAnswerDb]:
    """답변 작업용 저장소를 연다 (끝나면 세션을 닫는다). 대화 기록·내 약은 USE_MOCK_DB, 약 데이터는 MOCK_DRUG_DB를 따른다.

    세션 하나를 함께 쓴다: 대화 기록은 답을 만들기 전·후에만 쓰고, 여러 약을 동시에 찾을 때 약 데이터는
    도구 잠금(ToolContext.db_lock)으로 하나씩 쓴다.
    """
    need_db = not settings.use_mock_db or not settings.is_mock("drug_db")
    session = get_sessionmaker()() if need_db else None
    try:
        if settings.is_mock("drug_db"):
            drugs, retriever = MockPublicDataClient(), MockRetriever(MOCK_DRUGS)
        else:
            drugs, retriever = SqlDrugsRepository(session), PgVectorRetriever(session)
        if settings.use_mock_db:
            history, my_meds = _chat_history_memory, _medications_memory
            care_visits, date_memos = _care_visits_memory, _date_memos_memory
        else:
            history, my_meds = SqlChatHistoryRepository(session), SqlMedicationsRepository(session)
            care_visits, date_memos = SqlCareVisitsRepository(session), SqlDateMemosRepository(session)
        yield ChatAnswerDb(
            history=history, drugs=drugs, retriever=retriever, my_meds=my_meds,
            care_visits=care_visits, date_memos=date_memos,
        )
    finally:
        if session is not None:
            session.close()


ChatAnswerDbOpener = Callable[[], AbstractContextManager[ChatAnswerDb]]


def chat_answer_db_dep(settings: Settings = Depends(get_settings)) -> ChatAnswerDbOpener:
    """답변 작업이 쓸 저장소를 여는 함수 (테스트는 이 의존성을 바꿔 메모리 저장소를 넣는다)."""
    return lambda: open_chat_answer_db(settings)


# 지금 서버에서 돌고 있는 답변 작업 (서버 프로세스 하나 기준)
_chat_jobs = ChatJobs()


def chat_jobs_dep() -> ChatJobs:
    return _chat_jobs


def fail_interrupted_answers(settings: Settings) -> int:
    """서버가 시작할 때: 지난번에 만들던 답(pending)은 이어 갈 수 없으므로 error로 바꾼다. DB가 꺼져 있으면 넘어간다."""
    try:
        for repo in open_chat_history(settings):
            return repo.fail_pending()
    except Exception:
        logging.getLogger(__name__).warning("중단된 채팅 답변 정리 실패 (DB 연결 확인)", exc_info=True)
    return 0


def care_visits_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[CareVisitsRepository]:
    if settings.use_mock_db:
        yield _care_visits_memory
    else:
        yield from (SqlCareVisitsRepository(s) for s in db_session_dep())


def date_memos_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[DateMemosRepository]:
    if settings.use_mock_db:
        yield _date_memos_memory
    else:
        yield from (SqlDateMemosRepository(s) for s in db_session_dep())


def analysis_photos_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[AnalysisPhotosRepository]:
    """알약·약봉투 검색 화면에서 분석한 사진 (보기용으로 줄인 것)."""
    if settings.use_mock_db:
        yield _analysis_photos_memory
    else:
        yield from (SqlAnalysisPhotosRepository(s) for s in db_session_dep())


def consents_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[ConsentsRepository]:
    if settings.use_mock_db:
        yield _consents_memory
    else:
        yield from (SqlConsentsRepository(s) for s in db_session_dep())


def consent_forms_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[ConsentFormsRepository]:
    if settings.use_mock_db:
        yield _consent_forms_memory
    else:
        yield from (SqlConsentFormsRepository(s) for s in db_session_dep())


def ocr_jobs_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[OcrJobsRepository]:
    if settings.use_mock_db:
        yield _ocr_jobs_memory
    else:
        yield from (SqlOcrJobsRepository(s) for s in db_session_dep())


def users_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[UsersRepository]:
    if settings.use_mock_db:
        yield _users_memory
    else:
        yield from (SqlUsersRepository(s) for s in db_session_dep())


def sessions_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[SessionsRepository]:
    if settings.use_mock_db:
        yield _sessions_memory
    else:
        yield from (SqlSessionsRepository(s) for s in db_session_dep())


# 갱신된 토큰을 담는 응답 헤더. 프론트는 이 헤더가 있으면 저장된 토큰을 바꾼다.
REFRESHED_TOKEN_HEADER = "X-Access-Token"


@dataclass(frozen=True)
class AuthContext:
    """검증된 요청의 사용자 + 세션 id. 로그아웃은 sid를 폐기한다."""

    user: UserPublic
    sid: str
    # 최초 로그인 시각 (토큰을 갱신해도 그대로 물려준다 — 절대 수명 계산용)
    login_at: datetime | None = None


def auth_context_dep(
    response: Response,
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer_scheme),
    repo: UsersRepository = Depends(users_repo_dep),
    sessions: SessionsRepository = Depends(sessions_repo_dep),
    settings: Settings = Depends(get_settings),
) -> AuthContext:
    """Bearer 토큰을 검증하고 현재 로그인 사용자·세션을 돌려준다. 없거나 유효하지 않으면 401 오류."""
    if credentials is None:
        raise AppError("UNAUTHORIZED", "로그인이 필요합니다.", 401)
    ctx = verify_access_token(credentials.credentials, repo, sessions, settings)
    # 접속할 때마다 같은 세션(sid·최초 로그인 시각)으로 만료시간만 연장한다 (슬라이딩 세션)
    response.headers[REFRESHED_TOKEN_HEADER] = create_access_token(
        subject=str(ctx.user.id),
        sid=ctx.sid,
        secret_key=settings.jwt_secret_key,
        expires_minutes=settings.jwt_expire_minutes,
        login_at=ctx.login_at,
    )
    return ctx


def verify_access_token(
    token: str, repo: UsersRepository, sessions: SessionsRepository, settings: Settings
) -> AuthContext:
    """토큰을 검증한다 (HTTP 요청과 WebSocket이 함께 쓴다). 유효하지 않으면 401 오류."""
    claims = decode_access_token(token, settings.jwt_secret_key)
    try:
        user = repo.get_by_id(int(claims.subject)) if claims is not None else None
    except (TypeError, ValueError):
        user = None
    if user is None:
        raise AppError("INVALID_TOKEN", "유효하지 않은 토큰입니다.", 401)
    # 절대 수명: 갱신과 무관하게 최초 로그인부터 일정 시간이 지나면 재로그인 필요
    if datetime.now(timezone.utc) - claims.login_at > timedelta(hours=settings.jwt_absolute_lifetime_hours):
        raise AppError("SESSION_EXPIRED", "로그인 유효기간이 지났습니다. 다시 로그인하세요.", 401)
    if sessions.is_revoked(claims.sid):
        raise AppError("REVOKED_TOKEN", "로그아웃된 토큰입니다. 다시 로그인하세요.", 401)
    return AuthContext(
        user=UserPublic(id=user.id, login_id=user.login_id, nickname=user.nickname, created_at=user.created_at),
        sid=claims.sid,
        login_at=claims.login_at,
    )


def current_user_dep(ctx: AuthContext = Depends(auth_context_dep)) -> UserPublic:
    """기존 라우터 호환용. 검증된 현재 로그인 사용자만 돌려준다."""
    return ctx.user


def db_status_dep() -> bool:
    """테스트에서 덮어쓸 수 있도록 의존성으로 분리."""
    return check_db_connection()


# (약 번호, 품목기준코드) → (상대 성분별 병용금기, 전체 건수, 일부만 받았는지)
ComboTabooFetcher = Callable[[int, str], tuple[list[dict], int, bool]]


def make_combo_taboo_fetcher(settings: Settings, repo: object) -> ComboTabooFetcher | None:
    """병용금기 조회 함수. 저장된 게 있으면 DB에서, 없으면 DUR API를 불러 저장한다 (30일 지나면 다시 조회).

    사람 약 상세 화면과 AI 채팅의 병용 확인이 함께 쓴다. mock DB이거나 DUR 키가 없거나 저장소가 DB가 아니면 None.
    """
    from app.providers.public_data import dur

    if settings.is_mock("drug_db") or not (settings.dur_api_url and settings.dur_api_key):
        return None
    if not (hasattr(repo, "get_combo_taboos") and hasattr(repo, "save_combo_taboos")):
        return None

    def fetch(drug_id: int, item_code: str) -> tuple[list[dict], int, bool]:
        try:
            saved = repo.get_combo_taboos(drug_id)
            if saved is not None:
                return saved
            rows, total = factory.make_dur_client(settings).fetch_combo_taboos(item_code)
            items = dur.group_combo_taboos(rows)
            repo.save_combo_taboos(drug_id, items, total, len(rows) < total)
            return items, total, len(rows) < total
        except Exception:
            # 실패한 쿼리가 세션을 망가뜨리면 같은 요청의 다른 DB 작업(채팅의 다른 도구)까지 실패한다
            session = getattr(repo, "session", None)
            if session is not None:
                session.rollback()
            raise

    return fetch


# 품목기준코드 → (조회 시각, DUR 효능군 이름들). 효능군은 거의 바뀌지 않아 하루 동안 다시 부르지 않는다 (서버 메모리)
_efficacy_cache: dict[str, tuple[float, list[str]]] = {}
EFFICACY_TTL_SECONDS = 86400


def make_efficacy_lookup(settings: Settings) -> Callable[[str], list[str]] | None:
    """품목기준코드 → DUR 효능군 이름들 (조합 경고 F09). mock DB이거나 DUR 키가 없으면 None. 실패는 예외 그대로(저장 안 함)."""
    if settings.is_mock("drug_db") or not (settings.dur_api_url and settings.dur_api_key):
        return None

    def lookup(item_code: str) -> list[str]:
        cached = _efficacy_cache.get(item_code)
        if cached and time.monotonic() - cached[0] < EFFICACY_TTL_SECONDS:
            return cached[1]
        groups = factory.make_dur_client(settings).fetch_efficacy_groups(item_code)
        _efficacy_cache[item_code] = (time.monotonic(), groups)
        return groups

    return lookup


_ingredient_cache: dict[str, tuple[float, list[str]]] = {}


def make_ingredient_lookup(settings: Settings) -> Callable[[str], list[str]] | None:
    """품목기준코드 → 성분 이름들 (DUR 품목정보, 같은 성분 중복 판정). 약 데이터에 성분이 비어 있을 때만 부른다.

    서버 메모리에 하루 기억. mock DB이거나 DUR 키가 없으면 None. 실패는 예외 그대로(저장 안 함).
    """
    if settings.is_mock("drug_db") or not (settings.dur_api_url and settings.dur_api_key):
        return None

    def lookup(item_code: str) -> list[str]:
        cached = _ingredient_cache.get(item_code)
        if cached and time.monotonic() - cached[0] < EFFICACY_TTL_SECONDS:
            return cached[1]
        names = factory.make_dur_client(settings).fetch_ingredients(item_code)
        _ingredient_cache[item_code] = (time.monotonic(), names)
        return names

    return lookup


def dur_lookups_dep(
    settings: Settings = Depends(get_settings), drugs: DrugsRepository = Depends(drugs_repo_dep)
) -> DurLookups:
    """조합 경고(F08·F09)·복용 요약(F12)의 식약처 DUR 조회. 약 데이터가 mock이면 mock 예시 규칙으로 판정한다.

    병용금기는 상세 화면·채팅과 같은 함수(조회한 약만 DB에 저장), 효능군·성분(DB에 없을 때)은 서버 메모리에 하루 기억.
    """
    if settings.is_mock("drug_db"):
        return DurLookups(mock=True)
    fetch = make_combo_taboo_fetcher(settings, drugs)
    taboos = (lambda drug_id, item_code: fetch(drug_id, item_code)[0]) if fetch else None
    return DurLookups(taboos=taboos, efficacy=make_efficacy_lookup(settings), ingredients=make_ingredient_lookup(settings))


# 식약처 조회 (뒤에서 받는 줄이 하나여야 해서 요청마다 새로 만들지 않는다)
_drug_safety: StoredDrugSafety | None = None


def drug_safety_dep(settings: Settings = Depends(get_settings)) -> DrugSafetyProvider:
    """내 정보 '복용 주의'에 쓰는 성분 양·마약류·하루 용량·투여기간 기준."""
    global _drug_safety
    if settings.is_mock("drug_db"):
        return factory.make_drug_safety(settings)
    if _drug_safety is None:
        _drug_safety = StoredDrugSafety(factory.make_drug_safety(settings), SqlDrugSafetyLookups(get_sessionmaker()))
    return _drug_safety


def caution_prefetch_dep(settings: Settings = Depends(get_settings)) -> DrugSafetyProvider | None:
    """약 등록 직후 복용 주의 자료를 미리 받는 데 쓴다. mock이거나 키가 없으면 None (등록은 그대로 되게)."""
    if settings.is_mock("drug_db"):
        return None
    try:
        return drug_safety_dep(settings)
    except AppError:
        return None


def combo_taboo_dep(settings: Settings = Depends(get_settings), session: Session = Depends(db_session_dep)):
    """(약 번호, 품목기준코드) → 병용금기. 상세 화면에서 조회한 약만 `drug_combo_taboos`에 쌓인다. 키가 없거나 mock이면 501."""
    from app.core.exceptions import NotImplementedYetError

    fetch = make_combo_taboo_fetcher(settings, SqlDrugsRepository(session))
    if fetch is None:
        raise NotImplementedYetError("병용금기 조회는 DUR API 설정(DUR_API_URL, DUR_API_KEY)이 필요합니다.")
    return fetch


# ─── 알약 사진으로 약 찾기 (식약처 낱알식별 정보 + MedGemma 2 E4B 겉모습·각인) ───
from app.providers.public_data.mock import MOCK_PILLS  # noqa: E402
from app.providers.vision.base import VisionProvider  # noqa: E402
from app.repositories.pill_identities import (  # noqa: E402
    InMemoryPillIdentitiesRepository,
    PillIdentitiesRepository,
    SqlPillIdentitiesRepository,
)

_pills_memory = InMemoryPillIdentitiesRepository(MOCK_PILLS)
# 전체 다시 받기는 한 번에 하나만 (두 사진이 겹쳐도 두 번 받지 않게)
_pill_refresh_lock = threading.Lock()


def vision_dep(settings: Settings = Depends(get_settings)) -> VisionProvider:
    return factory.make_vision(settings)


def pill_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[PillIdentitiesRepository]:
    """낱알식별 정보. MOCK_DRUG_DB=false면 DB(pill_identities), 아니면 예시 알약."""
    if settings.is_mock("drug_db"):
        yield _pills_memory
    else:
        yield from (SqlPillIdentitiesRepository(s) for s in db_session_dep())


def _refresh_pills(settings: Settings) -> None:
    """뒤에서 낱알식별 정보를 전체로 다시 받는다 (1~2분). 이미 받는 중이면 하지 않는다."""
    from app.services.pill_photo import refresh_all

    if not _pill_refresh_lock.acquire(blocking=False):
        return
    try:
        with get_sessionmaker()() as session:
            refresh_all(factory.make_pill_id_client(settings), SqlPillIdentitiesRepository(session))
    except Exception:
        logging.getLogger(__name__).exception("낱알식별 정보 다시 받기 실패")
    finally:
        _pill_refresh_lock.release()


def pill_refresher_dep(settings: Settings = Depends(get_settings)) -> Callable[[], None] | None:
    """마지막으로 받은 지 7일이 지났을 때 뒤에서 전체를 다시 받는 함수. 약 데이터가 mock이거나 키가 없으면 None."""
    if settings.is_mock("drug_db") or not settings.pill_id_api_key:
        return None
    return lambda: _refresh_pills(settings)
