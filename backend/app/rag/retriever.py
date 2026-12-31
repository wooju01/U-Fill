"""검색기 인터페이스 + mock + pgvector 구현."""

import re
from abc import ABC, abstractmethod
from collections.abc import Sequence

from sqlalchemy import text
from sqlalchemy.orm import Session

from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.rules.animal_query import AnimalQuery
from app.schemas.drugs import DrugDetail, DrugKind
from app.schemas.search import SearchHit


class Retriever(ABC):
    @abstractmethod
    def search(self, query: str, query_vector: list[float], kind: DrugKind | None, top_k: int) -> list[SearchHit]:
        """질문과 질문 벡터로 관련 청크를 찾는다."""

    def search_by_name(self, query: str, kind: DrugKind | None, top_k: int) -> list[SearchHit]:
        """임베딩 없이 제품명 일치만 찾는다. 기본은 search 결과에서 이름 일치만 (PgVector는 SQL로 바로 찾음)."""
        return [h for h in self.search(query, [], kind, top_k) if h.match == "name"]

    def search_section(
        self, query_vector: list[float], section: str, limit: int, otc_only: bool = False,
        efficacy_words: Sequence[str] = (),
    ) -> list[SearchHit]:
        """사람 약에서 그 항목(효능·부작용 등)의 조각만 의미 검색한다. 약 하나당 하나, snippet은 그 항목 본문 전체.
        기본은 빈 목록 (지원하지 않는 검색기면 부르는 쪽이 다른 방법으로 찾는다)."""
        return []

    def is_efficacy_word(self, word: str) -> bool:
        """사람 약의 효능 글에 나오는 말인지 ('심근경색'). 기본은 아니오."""
        return False

    def search_by_efficacy_words(self, words: list[str], limit: int) -> list[SearchHit]:
        """효능 글에 그 말이 그대로 적힌 사람 약 (임베딩 없이 DB에서 바로). 약 하나당 하나. 기본은 빈 목록."""
        return []

    def search_animal_words(self, query: AnimalQuery, limit: int) -> list[SearchHit]:
        """제품명·성분에 찾을 낱말이 모두 적힌 동물용 약. 기본은 빈 목록."""
        return []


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
                            match="name" if name_match else "semantic",
                        )
                    )
        return sorted(hits, key=lambda h: h.score, reverse=True)[:top_k]


class PgVectorRetriever(Retriever):
    """제품명 일치(오타 허용) 결과를 먼저, 그다음 drug_chunks.embedding 코사인 거리(<=>) 결과를 돌려준다.

    약 하나당 결과는 하나. 제품명 일치는 임베딩이 아직 없는 약(막 받아 온 약)도 찾는다.
    """

    # pg_trgm word_similarity 기준 (0~1). '타이레롤' → '타이레놀정…' 이 0.6 정도
    NAME_SIMILARITY = 0.5
    # 제품명 일치 결과의 본문 미리보기 길이
    SNIPPET_CHARS = 300
    # 의미 검색에서 '효능' 항목에 주는 가산점(거리에서 뺌).
    # '속이 쓰릴 때' 검색에 속쓰림이 '부작용'으로 적힌 약이 먼저 나오지 않게 한다.
    EFFICACY_BOOST = 0.05
    # 벡터 인덱스(HNSW)로 먼저 뽑는 조각 수. 이 안에서 가산점과 약별 묶기를 한다.
    # 실측(24문항): 전부 견준 결과와 상위 10개 96%, 상위 50개 98%가 같음
    CANDIDATES = 400

    def __init__(self, session: Session) -> None:
        self.session = session

    def search(self, query: str, query_vector: list[float], kind: DrugKind | None, top_k: int) -> list[SearchHit]:
        hits = self.search_by_name(query, kind, top_k)
        seen = {h.drug_id for h in hits}
        if len(hits) < top_k:
            for h in self._search_by_vector(query_vector, kind, top_k + len(seen)):
                if h.drug_id not in seen and len(hits) < top_k:
                    hits.append(h)
                    seen.add(h.drug_id)
        return hits

    def search_by_name(self, query: str, kind: DrugKind | None, top_k: int) -> list[SearchHit]:
        q = query.strip()
        if not q:
            return []
        kind_filter = "AND d.kind = :kind" if kind else ""
        sql = text(
            f"""
            SELECT d.id AS drug_id, d.kind, d.product_name, d.permit_status, s.section_type, s.source, s.body,
                   CASE WHEN d.product_name ILIKE :name_like THEN 1.0
                        ELSE word_similarity(:q, d.product_name) END AS name_score
            FROM drugs d
            JOIN LATERAL (
                SELECT section_type, source, left(body, :snippet) AS body FROM drug_sections
                WHERE drug_id = d.id ORDER BY (section_type = '효능') DESC, id LIMIT 1
            ) s ON true
            WHERE (d.product_name ILIKE :name_like OR word_similarity(:q, d.product_name) >= :min_sim) {kind_filter}
            ORDER BY name_score DESC, length(d.product_name), d.product_name
            LIMIT :top_k
            """
        )
        params = {"q": q, "name_like": f"%{q}%", "min_sim": self.NAME_SIMILARITY,
                  "snippet": self.SNIPPET_CHARS, "top_k": top_k}
        if kind:
            params["kind"] = kind
        rows = self.session.execute(sql, params).mappings()
        return [self._hit(r, round(float(r["name_score"]), 3), "name") for r in rows]

    def _search_by_vector(self, query_vector: list[float], kind: DrugKind | None, limit: int) -> list[SearchHit]:
        rows = self._nearest(query_vector, kind, limit, self.CANDIDATES)
        if len(rows) < limit:
            # 후보에 다른 종류(동물용 약)나 같은 약의 조각이 많아 모자라면 전부 견준다
            rows = self._nearest(query_vector, kind, limit, None)
        return [self._hit(r, round(1 - float(r["distance"]), 3), "semantic") for r in rows]

    def _nearest(self, query_vector: list[float], kind: DrugKind | None, limit: int, candidates: int | None) -> list:
        """candidates개의 가까운 조각에서만 고른다 (None이면 모든 조각).

        ORDER BY 식이 인덱스 ix_drug_chunks_embedding_hnsw의 식(halfvec)과 같아야 인덱스를 쓴다. 인덱스가 없는 DB에서도
        결과는 맞고 느릴 뿐이다.
        """
        dim = len(query_vector)
        if candidates:
            # 이 트랜잭션에서만. 기본값 40이면 후보가 40개쯤에서 끊긴다
            self.session.execute(text("SELECT set_config('hnsw.ef_search', :n, true)"), {"n": str(candidates)})
            near = f"""SELECT id, section_id, body, embedding FROM drug_chunks WHERE embedding IS NOT NULL
                ORDER BY embedding::halfvec({dim}) <=> CAST(:qv AS halfvec({dim})) LIMIT :candidates"""
        else:
            near = "SELECT id, section_id, body, embedding FROM drug_chunks WHERE embedding IS NOT NULL"
        kind_filter = "WHERE d.kind = :kind" if kind else ""
        sql = text(
            f"""
            WITH near AS ({near}), ranked AS (
                SELECT d.id AS drug_id, d.kind, d.product_name, d.permit_status, s.section_type, s.source, c.body,
                       c.embedding <=> CAST(:qv AS vector) AS distance,
                       (c.embedding <=> CAST(:qv AS vector))
                         - CASE WHEN s.section_type = '효능' THEN :efficacy_boost ELSE 0 END AS rank_distance
                FROM near c
                JOIN drug_sections s ON s.id = c.section_id
                JOIN drugs d ON d.id = s.drug_id
                {kind_filter}
            ), best AS (
                SELECT DISTINCT ON (drug_id) * FROM ranked ORDER BY drug_id, rank_distance
            )
            SELECT * FROM best ORDER BY rank_distance LIMIT :limit
            """
        )
        params = {
            "qv": "[" + ",".join(f"{v:.7f}" for v in query_vector) + "]",
            "limit": limit,
            "efficacy_boost": self.EFFICACY_BOOST,
        }
        if candidates:
            params["candidates"] = candidates
        if kind:
            params["kind"] = kind
        return list(self.session.execute(sql, params).mappings())

    def search_section(
        self, query_vector: list[float], section: str, limit: int, otc_only: bool = False,
        efficacy_words: Sequence[str] = (),
    ) -> list[SearchHit]:
        # efficacy_words: 효능에 이 낱말 중 하나가 적힌 약만 ('콧물약 먹으면 졸려?' → 효능에 '콧물'이 있는 약의 부작용)
        # otc_only: 전문의약품은 뺀다 (증상으로 약을 소개할 때). etc_otc가 빈 약은 e약은요(일반의약품 위주)뿐이라 남긴다
        # 증상으로 약 찾기(C 방식): 찾을 낱말 벡터로 그 항목 조각만 보고, 약마다 가장 가까운 조각 하나 →
        # 리랭커에 넘길 글은 그 약의 그 항목 본문(가장 짧은 것) — scripts/rag_eval.py의 C와 같다
        sql = text(
            """
            WITH ranked AS (
                SELECT d.id AS drug_id, d.kind, d.product_name, d.permit_status, s.section_type, s.source,
                       c.embedding <=> CAST(:qv AS vector) AS distance
                FROM drug_chunks c
                JOIN drug_sections s ON s.id = c.section_id
                JOIN drugs d ON d.id = s.drug_id
                WHERE c.embedding IS NOT NULL AND d.kind = 'human' AND s.section_type = :section
                  AND (NOT :otc_only OR d.etc_otc IS DISTINCT FROM '전문의약품')
                  AND (NOT :by_efficacy OR EXISTS (
                      SELECT 1 FROM drug_sections e WHERE e.drug_id = d.id AND e.section_type = '효능'
                        AND e.body ILIKE ANY(CAST(:efficacy AS text[]))))
            ), best AS (
                SELECT DISTINCT ON (drug_id) * FROM ranked ORDER BY drug_id, distance
            )
            SELECT b.*, (SELECT body FROM drug_sections
                         WHERE drug_id = b.drug_id AND section_type = :section ORDER BY length(body) LIMIT 1) AS body
            FROM best b ORDER BY distance LIMIT :limit
            """
        )
        params = {"qv": "[" + ",".join(f"{v:.7f}" for v in query_vector) + "]", "section": section, "limit": limit,
                  "otc_only": otc_only, "by_efficacy": bool(efficacy_words),
                  "efficacy": [f"%{w}%" for w in efficacy_words] or ["%"]}
        rows = self.session.execute(sql, params).mappings()
        return [self._hit(r, round(1 - float(r["distance"]), 3), "semantic") for r in rows]

    # 견줄 효능 글. DUR의 효능은 '약효 분류: …. 성분: ….'이라 성분 이름이 걸리지 않게 성분 앞까지만 보고,
    # 나머지는 화면에 보이는 앞부분만 본다 (긴 허가정보 뒤쪽에는 '갑상선 기능저하증 등은 제외' 같은 말이 있다)
    _EFFICACY_TEXT = "CASE WHEN s.source = :dur THEN split_part(s.body, '성분:', 1) ELSE left(s.body, :snippet) END"

    @staticmethod
    def _word_pattern(word: str) -> str:
        """낱말이 시작하는 자리에서만 맞는 정규식 ('반하'가 '수반하는'에 걸리지 않게). 글자 사이 띄어쓰기는 무시한다."""
        return "(^|[^가-힣A-Za-z0-9])" + r"\s*".join(re.escape(ch) for ch in word)

    def is_efficacy_word(self, word: str) -> bool:
        # 성분 이름('비타민E')은 효능 글에 나와도 증상·병 이름이 아니다
        sql = text(
            f"""
            SELECT EXISTS (
                SELECT 1 FROM drug_sections s JOIN drugs d ON d.id = s.drug_id
                WHERE d.kind = 'human' AND s.section_type = '효능' AND {self._EFFICACY_TEXT} ~* :pattern
            ) AND NOT EXISTS (SELECT 1 FROM drugs WHERE kind = 'human' AND :word = ANY(ingredients))
            """
        )
        params = {"pattern": self._word_pattern(word), "word": word, "dur": DUR_SOURCE,
                  "snippet": self.SNIPPET_CHARS}
        return bool(self.session.execute(sql, params).scalar())

    def search_by_efficacy_words(self, words: list[str], limit: int) -> list[SearchHit]:
        """AI 서버를 쓰지 않아 채팅이 답을 쓰는 중에도 바로 나온다.

        순서: 말한 증상이 많이 적힌 약 → 설명 글이 있는 약(DUR은 약효 분류뿐이라 뒤로) → 그 말이 앞쪽에 적힌 약(주된 효능)
        → 효능 글이 짧은 약.
        """
        if not words:
            return []
        matched = [f"({self._EFFICACY_TEXT} ~* :p{i})" for i in range(len(words))]
        sql = text(
            f"""
            WITH matched AS (
                SELECT s.drug_id, s.section_type, s.source, s.body, d.kind, d.product_name, d.permit_status,
                       {" + ".join(f"{m}::int" for m in matched)} AS found,
                       (s.source = :dur) AS dur,
                       length(substring(regexp_replace({self._EFFICACY_TEXT}, '^\\s*이 약은\\s*', '') FROM '(?i)^(.*?)' || :any)) AS place
                FROM drug_sections s JOIN drugs d ON d.id = s.drug_id
                WHERE d.kind = 'human' AND s.section_type = '효능' AND ({" OR ".join(matched)})
            ), best AS (
                SELECT DISTINCT ON (drug_id) * FROM matched ORDER BY drug_id, found DESC, dur, place
            )
            SELECT drug_id, kind, product_name, permit_status, section_type, source, left(body, :snippet) AS body
            FROM best ORDER BY found DESC, dur, place, length(body), product_name, drug_id LIMIT :limit
            """
        )
        patterns = [self._word_pattern(w) for w in words]
        params = {"dur": DUR_SOURCE, "snippet": self.SNIPPET_CHARS, "limit": limit,
                  "any": "(?:" + "|".join(p.replace("(^|", "(?:^|", 1) for p in patterns) + ")",
                  **{f"p{i}": p for i, p in enumerate(patterns)}}
        return [self._hit(r, 1.0, "word") for r in self.session.execute(sql, params).mappings()]

    def search_animal_words(self, query: AnimalQuery, limit: int) -> list[SearchHit]:
        """동물을 말했으면 그 동물이 적힌 약만. 적히지 않은 약은 다른 동물 약('강아지 설사'에 돼지 백신)일 수 있어 뺀다."""
        ingredients = "array_to_string(d.ingredients, ' ')"
        written = [*query.words, *([query.species] if query.species else [])]
        if not written and not query.classes:
            return []
        where = [f"(d.product_name || ' ' || {ingredients}) ~* :p{i}" for i in range(len(written))]
        where += [f"{ingredients} ~* :c{i}" for i in range(len(query.classes))]
        # 약 종류는 수천 개가 맞을 수 있어, 한 성분만 늘어서지 않게 성분마다 하나씩 돌아가며 보여 준다
        order = f"row_number() OVER (PARTITION BY {ingredients} ORDER BY length(d.product_name), d.id), " if query.classes else ""
        sql = text(
            f"""
            SELECT d.id AS drug_id, d.kind, d.product_name, d.permit_status, s.section_type, s.source, s.body
            FROM drugs d
            JOIN LATERAL (
                SELECT section_type, source, left(body, :snippet) AS body FROM drug_sections
                WHERE drug_id = d.id ORDER BY id LIMIT 1
            ) s ON true
            WHERE {" AND ".join(["d.kind = 'animal'", *where])}
            ORDER BY {order}length(d.product_name), d.product_name, d.id LIMIT :limit
            """
        )
        params = {"snippet": self.SNIPPET_CHARS, "limit": limit, **{f"p{i}": p for i, p in enumerate(written)},
                  **{f"c{i}": p for i, p in enumerate(query.classes)}}
        return [self._hit(r, 1.0, "word") for r in self.session.execute(sql, params).mappings()]

    @staticmethod
    def _hit(r, score: float, match: str) -> SearchHit:
        return SearchHit(
            drug_id=r["drug_id"], kind=r["kind"], product_name=r["product_name"],
            section_type=r["section_type"], snippet=r["body"], score=score, source=r["source"], match=match,
            permit_status=r["permit_status"],
        )
