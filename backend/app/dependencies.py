"""FastAPI 의존성: 설정(USE_MOCK)에 맞는 프로바이더와 저장소를 골라 라우터에 넘긴다."""

from collections.abc import Iterator

import logging
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from collections.abc import Callable

from fastapi import BackgroundTasks, Depends
from sqlalchemy.orm import Session

from app.core.config import Settings, get_settings
from app.db.database import check_db_connection, get_sessionmaker
from app.providers import factory
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.public_data.mock import MOCK_DRUGS, MockPublicDataClient
from app.providers.public_data.animal_csv import LISTED as ANIMAL_LISTED
from app.providers.public_data.animal_csv import SOURCE as ANIMAL_SOURCE
from app.providers.public_data.animal_csv import UNLISTED as ANIMAL_UNLISTED
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.providers.public_data.e_drug import SOURCE as E_DRUG_SOURCE
from app.services import drug_loader
from app.rag.retriever import MockRetriever, PgVectorRetriever, Retriever
from app.repositories.drugs import DrugsRepository, SqlDrugsRepository
from app.schemas.search import SearchHit
from app.repositories.my_meds import InMemoryMyMedsRepository, MyMedsRepository, SqlMyMedsRepository, demo_seed
from app.repositories.ocr_jobs import InMemoryOcrJobsRepository, OcrJobsRepository, SqlOcrJobsRepository

# 시연용 가짜 프로필 (로그인 없음)
DEMO_PROFILE_ID = "demo"

# mock 저장소 (서버 재시작 시 초기화)
_my_meds_memory = InMemoryMyMedsRepository(demo_seed(DEMO_PROFILE_ID))
_ocr_jobs_memory = InMemoryOcrJobsRepository()


# ---------- 외부 연동 ----------

def llm_dep(settings: Settings = Depends(get_settings)) -> LLMProvider:
    return factory.make_llm(settings)


def embedding_dep(settings: Settings = Depends(get_settings)) -> EmbeddingProvider:
    return factory.make_embedding(settings)


def ocr_dep(settings: Settings = Depends(get_settings)) -> OCRProvider:
    return factory.make_ocr(settings)


def public_data_dep(settings: Settings = Depends(get_settings)) -> PublicDataClient:
    return factory.make_public_data(settings)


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


def _embed_in_background(drugs, settings: Settings) -> None:
    """요청이 끝난 뒤 새로 받은 약을 임베딩한다. 실패해도 일괄 적재 스크립트가 나중에 채운다."""
    try:
        with get_sessionmaker()() as session:
            drug_loader.embed_and_save(drugs, factory.make_embedding(settings), SqlDrugsRepository(session))
    except Exception:
        logging.getLogger(__name__).exception("백그라운드 임베딩 실패")


def _complete_in_background(drugs, name: str, settings: Settings) -> None:
    """스트리밍 검색 뒤: 빠른 조회로 넣은 약의 전체 정보를 받아 채우고 임베딩한다."""
    try:
        with get_sessionmaker()() as session:
            drug_loader.complete_and_embed(
                drugs, name, factory.make_embedding(settings), SqlDrugsRepository(session), STREAM_FETCH_LIMIT
            )
    except Exception:
        logging.getLogger(__name__).exception("백그라운드 정보 채우기·임베딩 실패")


def _name_apis(settings: Settings) -> dict[str, list[drug_loader.NameApi]]:
    """종류별로 제품명을 실시간 조회할 API (설정이 있는 것만)."""
    apis: dict[str, list[drug_loader.NameApi]] = {"human": [], "animal": []}
    if settings.e_drug_api_url and settings.data_go_kr_api_key:
        apis["human"].append(drug_loader.NameApi(factory.make_e_drug_client(settings), E_DRUG_SOURCE, "human"))
    if settings.dur_api_url and settings.dur_api_key:
        dur = factory.make_dur_client(settings)
        # 스트리밍 검색은 목록만 먼저 보여 주고(빠름), 유형별 상세는 백그라운드에서 받아 채운다
        apis["human"].append(drug_loader.NameApi(dur, DUR_SOURCE, "human", quick=dur.quick()))
    if settings.animal_api_url and settings.animal_api_key:
        client = factory.make_animal_client(settings)
        # 최신 자료(15112723)가 아니면, DB(2023 목록)에 없던 약은 '2023 허가 목록에 없음'(허가 취소 가능성)으로 적어 넣는다
        status = ANIMAL_LISTED if client.is_latest else ANIMAL_UNLISTED
        apis["animal"].append(drug_loader.NameApi(client, ANIMAL_SOURCE, "animal", new_drug_status=status))
    return apis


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
) -> Iterator[Callable[[str, str | None], Iterator[tuple[str, list[SearchHit]]]] | None]:
    """통합 검색 스트리밍용: 검색어를 공공 API에 실시간으로 찾아, API 응답이 올 때마다 (출처, 결과)를 돌려주는 함수.

    DB에 없던 약은 바로 저장하고(임베딩 없이), 임베딩은 응답을 다 보낸 뒤 백그라운드로 한다.
    mock 모드거나 API 설정이 하나도 없으면 None (의미 검색만).
    """
    apis = _name_apis(settings)
    if settings.is_mock("drug_db") or not any(apis.values()):
        yield None
        return
    for session in db_session_dep():

        def search(name: str, kind: str | None) -> Iterator[tuple[str, list[SearchHit]]]:
            if not drug_loader.looks_like_product_name(name):
                return
            chosen = [na for k in ([kind] if kind in apis else list(apis)) for na in apis[k]]
            repo = SqlDrugsRepository(session)
            seen: set[int] = set()
            # API들을 동시에 부르고, 먼저 응답한 API부터 저장해 보여 준다 (공공 API 응답 시간이 1~50초로 들쭉날쭉)
            with ThreadPoolExecutor(max_workers=len(chosen)) as pool:
                futures = {pool.submit(drug_loader.quick_search, na, name, STREAM_FETCH_LIMIT): na for na in chosen}
                for future in as_completed(futures):
                    na = futures[future]
                    try:
                        shown, new = drug_loader.save_fetched(na, future.result(), repo)
                    except Exception:
                        # API 하나가 안 되면 건너뛰고 나머지 결과만 보여 준다
                        logging.getLogger(__name__).warning("공공 API 실시간 조회 실패: %s", na.source, exc_info=True)
                        session.rollback()
                        continue
                    if new:
                        background.add_task(_complete_in_background, new, name, settings)
                    hits = [_to_hit(d, i, na.kind, na.source) for d, i in shown if i not in seen]
                    seen.update(i for _, i in shown)
                    yield na.source, hits

        yield search


def my_meds_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[MyMedsRepository]:
    if settings.use_mock:
        yield _my_meds_memory
    else:
        yield from (SqlMyMedsRepository(s) for s in db_session_dep())


def ocr_jobs_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[OcrJobsRepository]:
    if settings.use_mock:
        yield _ocr_jobs_memory
    else:
        yield from (SqlOcrJobsRepository(s) for s in db_session_dep())


def profile_id_dep() -> str:
    return DEMO_PROFILE_ID


def db_status_dep() -> bool:
    """테스트에서 덮어쓸 수 있도록 의존성으로 분리."""
    return check_db_connection()
