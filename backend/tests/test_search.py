from tests.conftest import assert_ok


def test_unified_search(client):
    body = assert_ok(client.get("/api/v1/search", params={"q": "와파린"}))
    assert body["hits"] and body["hits"][0]["product_name"] == "항응고정 (예시)"


def test_name_query_shows_only_name_matches(client):
    # mock 검색기는 제품명이 맞으면 match="name"(score 0.9)이라 정확 일치(1.0)는 아니다 → 서비스 단위로 확인
    from app.schemas.search import SearchHit
    from app.services.search import unified_search
    from app.providers.embedding.mock import MockEmbedding
    from app.providers.llm.mock import MockLLM

    def hit(i, match, score):
        return SearchHit(drug_id=i, kind="human", product_name=f"약{i}", section_type="효능",
                         snippet="-", score=score, source="t", match=match)

    class FakeRetriever:
        def search(self, query, query_vector, kind, top_k):
            return [hit(1, "name", 1.0), hit(2, "name", 0.6), hit(3, "semantic", 0.7)]

    res = unified_search(MockEmbedding(8), FakeRetriever(), MockLLM(), "약1", None, 5)
    assert [h.drug_id for h in res.hits] == [1]
