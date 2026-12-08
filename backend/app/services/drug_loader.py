"""DB에 없는 제품명을 검색하면 공공 API(e약은요 → DUR 품목정보 순)에서 바로 받아 와 저장한다 (F02·F06 보조).

저장은 바로 하고(제품명 검색에 곧장 나옴), 청킹·임베딩은 시간이 걸리므로 호출하는 쪽이 백그라운드로 돌린다.
"""

from typing import Protocol

from app.providers.embedding.base import EmbeddingProvider
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.providers.public_data.e_drug import FetchedDrug
from app.rag.indexer import build_chunk_vectors

# 한 번에 받아 오는 최대 건수
FETCH_LIMIT = 30

# 출처별로 저장만 하고 임베딩하지 않는 항목 (DUR 보관법은 검색에 쓸모가 적음)
SKIP_EMBED_BY_SOURCE: dict[str, frozenset[str]] = {DUR_SOURCE: frozenset({"보관법"})}


class NameSearchApi(Protocol):
    def search_by_name(self, item_name: str, limit: int = 30) -> list[FetchedDrug]: ...


class DrugWriter(Protocol):
    def has_source(self, item_code: str, source: str) -> bool: ...
    def sections_to_store(self, fetched: FetchedDrug, source: str) -> FetchedDrug: ...
    def save_drug(self, kind: str, fetched: FetchedDrug, source: str, chunks: list) -> int: ...
    def commit(self) -> None: ...


def looks_like_product_name(query: str) -> bool:
    """띄어쓰기 없는 짧은 검색어만 제품명으로 보고 API를 부른다 (문장 검색은 의미 검색만)."""
    q = query.strip()
    return 2 <= len(q) <= 30 and not any(ch.isspace() for ch in q)


def fetch_and_save_by_name(
    apis: list[tuple[NameSearchApi, str]], repo: DrugWriter, name: str
) -> list[tuple[FetchedDrug, str]]:
    """출처 순서대로 제품명을 찾아, 그 출처 정보가 아직 없는 약만 저장(임베딩 없이)한다.

    apis: (클라이언트, 출처 이름) 목록. e약은요를 먼저 둔다 (DUR은 e약은요가 있는 약에 '주의사항'만 보탬).
    돌려주는 값: 새로 저장한 (약, 출처) 목록 — 백그라운드 임베딩용.
    """
    saved: list[tuple[FetchedDrug, str]] = []
    for api, source in apis:
        for d in api.search_by_name(name, FETCH_LIMIT):
            if not d.item_code or repo.has_source(d.item_code, source):
                continue
            d = repo.sections_to_store(d, source)
            repo.save_drug("human", d, source, [])
            repo.commit()
            saved.append((d, source))
    return saved


def embed_and_save(items: list[tuple[FetchedDrug, str]], embedder: EmbeddingProvider, repo: DrugWriter) -> None:
    """새로 받은 약들의 청크를 임베딩해 저장한다 (백그라운드 작업용)."""
    for d, source in items:
        skip = SKIP_EMBED_BY_SOURCE.get(source, frozenset())
        repo.save_drug("human", d, source, build_chunk_vectors(d.product_name, d.sections, embedder, skip))
        repo.commit()
