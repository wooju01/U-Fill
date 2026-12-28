"""통합 검색(F06)에서 제품명을 공공 API에 실시간으로 찾아, DB에 없는 약을 바로 받아 와 저장한다.

사람 약: e약은요 → DUR 품목정보 순. 동물용 약: 농림축산검역본부 허가 현황 API(odcloud).

저장은 바로 하고(제품명 검색에 곧장 나옴), 청킹·임베딩은 시간이 걸리므로 호출하는 쪽이 백그라운드로 돌린다.
"""

import logging
from collections.abc import Callable
from dataclasses import dataclass, replace
from typing import Protocol

from app.core.exceptions import AppError
from app.providers.drug_label.base import DrugLabel
from app.providers.drug_label.mfds import E_DRUG_SOURCE as LABEL_E_DRUG_SOURCE
from app.providers.drug_label.mfds import PERMIT_SOURCE
from app.providers.embedding.base import EmbeddingProvider
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.providers.public_data.e_drug import FetchedDrug
from app.rag.indexer import build_chunk_vectors
from app.schemas.drugs import DrugSection

logger = logging.getLogger(__name__)

# 한 번에 받아 오는 최대 건수
FETCH_LIMIT = 30

# 출처별로 저장만 하고 임베딩하지 않는 항목 (DUR 보관법은 검색에 쓸모가 적음)
# 허가정보는 약 하나가 70조각까지 나와 CPU에서 2분 넘게 걸려서(실측) 효능만 임베딩한다 — 제품명 검색·상세 화면에는 모두 나온다
SKIP_EMBED_BY_SOURCE: dict[str, frozenset[str]] = {
    DUR_SOURCE: frozenset({"보관법"}),
    PERMIT_SOURCE: frozenset({"사용법", "주의사항", "부작용", "상호작용", "보관법"}),
}


class NameSearchApi(Protocol):
    def search_by_name(self, item_name: str, limit: int = 30) -> list[FetchedDrug]: ...


@dataclass(frozen=True)
class NameApi:
    """제품명으로 찾을 API 하나."""

    api: NameSearchApi
    source: str  # 출처 이름 (drug_sections.source)
    kind: str  # 저장할 약 종류 (human / animal)
    # DB에 없던 약을 새로 넣을 때 적는 허가 상태 (예전 자료 API면 '최신 허가 목록에 없음')
    new_drug_status: str | None = None
    # 화면에 먼저 보여 줄 빠른 조회 (DUR: 목록만). 있으면 스트리밍은 이것을 쓰고, 백그라운드에서 api로 다시 받아 채운다
    quick: NameSearchApi | None = None


class DrugWriter(Protocol):
    def has_drug(self, item_code: str) -> bool: ...
    def drug_id(self, item_code: str) -> int | None: ...
    def has_source(self, item_code: str, source: str) -> bool: ...
    def sections_to_store(self, fetched: FetchedDrug, source: str) -> FetchedDrug: ...
    def save_drug(self, kind: str, fetched: FetchedDrug, source: str, chunks: list) -> int: ...
    def commit(self) -> None: ...


def looks_like_product_name(query: str) -> bool:
    """띄어쓰기 없는 짧은 검색어만 제품명으로 보고 API를 부른다 (문장 검색은 의미 검색만)."""
    q = query.strip()
    return 2 <= len(q) <= 30 and not any(ch.isspace() for ch in q)


def fetch_and_save_by_name(apis: list[NameApi], repo: DrugWriter, name: str) -> list[tuple[FetchedDrug, NameApi]]:
    """API 순서대로 제품명을 찾아, 그 출처 정보가 아직 없는 약만 저장(임베딩 없이)한다.

    사람 약은 e약은요를 먼저 둔다 (DUR은 e약은요가 있는 약에 '주의사항'만 보탬).
    돌려주는 값: 새로 저장한 (약, API) 목록 — 백그라운드 임베딩용.
    """
    saved: list[tuple[FetchedDrug, NameApi]] = []
    for na in apis:
        for d in na.api.search_by_name(name, FETCH_LIMIT):
            if not d.item_code or repo.has_source(d.item_code, na.source):
                continue
            if na.new_drug_status and not repo.has_drug(d.item_code):
                d = replace(d, permit_status=na.new_drug_status)
            d = repo.sections_to_store(d, na.source)
            repo.save_drug(na.kind, d, na.source, [])
            repo.commit()
            saved.append((d, na))
    return saved


def quick_search(na: NameApi, name: str, limit: int = FETCH_LIMIT) -> list[FetchedDrug]:
    """화면에 먼저 보여 줄 조회 (빠른 조회가 있으면 그것). DB를 쓰지 않아 여러 API를 동시에 불러도 된다."""
    return (na.quick or na.api).search_by_name(name, limit)


def quick_search_with_retry(na: NameApi, name: str, limit: int = FETCH_LIMIT) -> list[FetchedDrug]:
    """quick_search가 실패하면(시간 초과 등) 한 번만 더 부른다 (스트리밍 검색용, 사용자 결정). 두 번째도 실패하면 그 오류를 낸다."""
    try:
        return quick_search(na, name, limit)
    except Exception as error:
        # AppError 문구에는 키가 든 요청 주소가 없다. 다른 오류는 내용을 모르니 종류만 남긴다
        reason = error.message if isinstance(error, AppError) else type(error).__name__
        logger.warning("공공 API 한 번 더 시도: %s (%s)", na.source, reason)
    return quick_search(na, name, limit)


def save_fetched(
    na: NameApi, fetched: list[FetchedDrug], repo: DrugWriter
) -> tuple[list[tuple[FetchedDrug, int]], list[tuple[FetchedDrug, NameApi]]]:
    """받은 약 중 DB에 없던 것은 임베딩 없이 바로 저장하고, 모두에 DB id를 붙여 돌려준다 (스트리밍 검색용).

    돌려주는 값: ([(받은 약, DB id)], [새로 저장한 (약, API)] — 백그라운드에서 채우고 임베딩할 것)
    """
    shown: list[tuple[FetchedDrug, int]] = []
    new: list[tuple[FetchedDrug, NameApi]] = []
    for d in fetched:
        if not d.item_code:
            continue
        # e약은요가 있는 약에는 허가정보를 넣지 않는다 (채팅 저장 save_labels와 같은 규칙, e약은요가 기본 정보)
        skip = na.source == PERMIT_SOURCE and repo.has_source(d.item_code, LABEL_E_DRUG_SOURCE)
        if not skip and not repo.has_source(d.item_code, na.source):
            if na.new_drug_status and not repo.has_drug(d.item_code):
                d = replace(d, permit_status=na.new_drug_status)
            stored = repo.sections_to_store(d, na.source)
            repo.save_drug(na.kind, stored, na.source, [])
            new.append((stored, na))
        drug_id = repo.drug_id(d.item_code)
        if drug_id is not None:
            shown.append((d, drug_id))
    repo.commit()
    return shown, new


def complete_and_embed(
    items: list[tuple[FetchedDrug, NameApi]], name: str, embedder: EmbeddingProvider, repo: DrugWriter,
    limit: int = FETCH_LIMIT,
    before_each: Callable[[], object] | None = None,
) -> None:
    """스트리밍 검색 뒤 백그라운드 작업: 빠른 조회로 넣은 약은 전체 정보를 다시 받아 바꾼 뒤 임베딩한다."""
    done: list[tuple[FetchedDrug, NameApi]] = []
    for na in dict.fromkeys(na for _, na in items):
        mine = [d for d, n in items if n is na]
        if na.quick:
            full = {d.item_code: d for d in na.api.search_by_name(name, limit)}
            mine = [repo.sections_to_store(replace(full[d.item_code], permit_status=d.permit_status), na.source)
                    if d.item_code in full else d for d in mine]
        done += [(d, na) for d in mine]
    embed_and_save(done, embedder, repo, before_each)


def embed_and_save(
    items: list[tuple[FetchedDrug, NameApi]],
    embedder: EmbeddingProvider,
    repo: DrugWriter,
    before_each: Callable[[], object] | None = None,
) -> None:
    """새로 받은 약들의 청크를 임베딩해 저장한다 (백그라운드 작업용).

    before_each: 약 하나를 임베딩하기 전에 부름 — 허가정보는 글이 길어 오래 걸리므로 채팅 답변이 먼저 끝나기를 기다리는 데 쓴다.
    """
    for d, na in items:
        if before_each:
            before_each()
        skip = SKIP_EMBED_BY_SOURCE.get(na.source, frozenset())
        repo.save_drug(na.kind, d, na.source, build_chunk_vectors(d.product_name, d.sections, embedder, skip))
        repo.commit()


class LabelNameSearch:
    """식약처 설명서 검색(허가정보)을 제품명 실시간 조회(NameApi)처럼 쓰게 감싼다 (약 봉투 분석용)."""

    def __init__(self, search: Callable[[str, int], list[DrugLabel]]) -> None:
        self._search = search

    def search_by_name(self, item_name: str, limit: int = FETCH_LIMIT) -> list[FetchedDrug]:
        return [label_to_fetched(label) for label in self._search(item_name, limit) if label.item_code and label.sections]


# ---------- AI 채팅(F07)에서 식약처 약 설명서를 찾았을 때 ----------
# 채팅이 식약처에서 받은 설명서를 버리지 않고 우리 약 데이터에 넣는다. 다음 질문은 '우리 약 검색'에서 바로 찾는다.
# 저장은 AI에게 넘기려고 자르기 전 원문 그대로 한다 (자른 글을 넣으면 DB가 반쪽 설명서가 된다).
# 백과사전(네이버·위키백과)은 요약뿐이고 공식 자료가 아니라 넣지 않는다.
LABEL_SOURCES = (LABEL_E_DRUG_SOURCE, PERMIT_SOURCE)


def label_to_fetched(label: DrugLabel) -> FetchedDrug:
    """설명서를 적재와 같은 모양으로 바꾼다. 같은 항목은 줄을 바꿔 하나로 합친다 (e약은요 적재와 같게)."""
    merged: dict[str, list[str]] = {}
    for s in label.sections:
        merged.setdefault(s.section_type, []).append(s.body)
    return FetchedDrug(
        item_code=label.item_code,
        product_name=label.product_name,
        company_name=label.company_name or None,
        image_url=label.image_url,
        updated_at=label.updated_at,
        sections=[
            DrugSection(section_type=t, body="\n".join(bodies), source=label.source)  # type: ignore[arg-type]
            for t, bodies in merged.items()
        ],
        etc_otc=label.etc_otc or None,
        narcotic_kind=label.narcotic,
        ingredients=list(label.ingredients),
    )


def save_labels(labels: list[DrugLabel], repo: DrugWriter) -> list[tuple[FetchedDrug, str]]:
    """채팅에서 찾은 설명서를 임베딩 없이 바로 저장한다. 돌려주는 값: 새로 저장한 (약, 출처) — 임베딩용.

    좋은 자료를 못한 자료로 덮지 않는다:
    - 같은 출처가 이미 있는 약은 다시 넣지 않는다
    - e약은요가 있는 약에는 허가정보를 넣지 않는다 (e약은요가 기본 정보)
    - DUR만 있던 약은 허가정보가 효능(약효 분류 한 줄)을 대신한다 — 저장소(save_drug)가 처리
    """
    saved: list[tuple[FetchedDrug, str]] = []
    for label in labels:
        code = label.item_code
        if not code or label.source not in LABEL_SOURCES or not label.sections:
            continue
        # 허가가 끝난 약을 넣으면 약 봉투 분석이 '약 데이터에 있어요'로 보여 준다 (허가 취하 안내가 사라짐)
        if label.cancelled:
            continue
        if repo.has_source(code, label.source):
            continue
        if label.source == PERMIT_SOURCE and repo.has_source(code, LABEL_E_DRUG_SOURCE):
            continue
        fetched = label_to_fetched(label)
        repo.save_drug("human", fetched, label.source, [])
        repo.commit()
        saved.append((fetched, label.source))
    return saved


def embed_labels(
    saved: list[tuple[FetchedDrug, str]],
    embedder: EmbeddingProvider,
    repo: DrugWriter,
    before_each: Callable[[], object] | None = None,
) -> None:
    """save_labels로 넣은 약의 청크를 임베딩해 저장한다 (채팅 응답 뒤 백그라운드).

    before_each: 약 하나를 임베딩하기 전에 부름 — 진행 중인 채팅 답변이 끝나기를 기다리는 데 쓴다.
    """
    for fetched, source in saved:
        if before_each:
            before_each()
        repo.save_drug("human", fetched, source, build_chunk_vectors(fetched.product_name, fetched.sections, embedder))
        repo.commit()
