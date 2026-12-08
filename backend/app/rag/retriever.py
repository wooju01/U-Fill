"""검색기 인터페이스 + mock + pgvector 자리."""

from abc import ABC, abstractmethod

from app.core.exceptions import NotImplementedYetError
from app.schemas.drugs import DrugDetail, DrugKind
from app.schemas.search import SearchHit


class Retriever(ABC):
    @abstractmethod
    def search(self, query: str, query_vector: list[float], kind: DrugKind | None, top_k: int) -> list[SearchHit]:
        """질문과 질문 벡터로 관련 청크를 찾는다."""


class MockRetriever(Retriever):
    """벡터 대신 단순 글자 포함 여부로 찾는 mock."""

    def __init__(self, drugs: list[DrugDetail]) -> None:
        self.drugs = drugs

    def search(self, query: str, query_vector: list[float], kind: DrugKind | None, top_k: int) -> list[SearchHit]:
        q = query.strip()
        hits: list[SearchHit] = []
        for d in self.drugs:
            if kind and d.kind != kind:
                continue
            # 질문이 이름의 일부이거나, 문장 속에 성분명·제품명(첫 단어)이 들어 있으면 일치로 본다
            keywords = [*d.ingredients, d.product_name.split(" ")[0]]
            name_match = q in d.product_name or any(q in i or i in q for i in keywords)
            for s in d.sections:
                if name_match or q in s.body:
                    hits.append(
                        SearchHit(
                            drug_id=d.id,
                            kind=d.kind,
                            product_name=d.product_name,
                            section_type=s.section_type,
                            snippet=s.body,
                            score=0.9 if name_match else 0.5,
                            source=s.source,
                        )
                    )
        return sorted(hits, key=lambda h: h.score, reverse=True)[:top_k]


class PgVectorRetriever(Retriever):
    """drug_chunks.embedding에 코사인 거리(<=>)로 검색하는 자리."""

    def search(self, query: str, query_vector: list[float], kind: DrugKind | None, top_k: int) -> list[SearchHit]:
        # TODO: SELECT ... ORDER BY embedding <=> :query_vector LIMIT :top_k
        raise NotImplementedYetError("pgvector 검색은 아직 구현되지 않았습니다. USE_MOCK=true로 실행하세요.")
