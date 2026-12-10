from tests.conftest import assert_ok


def test_unified_search(client, auth_headers):
    body = assert_ok(client.get("/api/v1/search", params={"q": "와파린"}, headers=auth_headers))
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


def test_unified_search_stream(client, auth_headers):
    import json

    # 검색도 로그인 필수 (health·auth 외 전 API)
    res = client.get("/api/v1/search/stream", params={"q": "와파린"}, headers=auth_headers)
    assert res.status_code == 200 and res.headers["content-type"].startswith("application/x-ndjson")
    events = [json.loads(line) for line in res.text.splitlines() if line]
    assert events[0]["type"] == "start" and events[0]["disclaimer"]
    assert events[-1]["type"] == "done"
    # mock 모드에는 공공 API가 없어 의미 검색 결과만 온다
    assert [e["stage"] for e in events if e["type"] == "hits"] == ["semantic"]
    last = [e for e in events if e["type"] == "hits"][-1]
    assert last["hits"][0]["product_name"] == "항응고정 (예시)"
    assert any(e["type"] == "answer" for e in events)


def test_stream_sends_each_api_result_without_db_search():
    from app.providers.embedding.mock import MockEmbedding
    from app.providers.llm.mock import MockLLM
    from app.schemas.search import SearchHit
    from app.services.search import unified_search_stream

    def hit(i):
        return SearchHit(drug_id=i, kind="human", product_name=f"약{i}", section_type="효능",
                         snippet="-", score=1.0, source="t", match="name")

    class NoRetriever:
        def search_by_name(self, *a):
            return []  # 저장된 정보에는 없음 → API를 부른다

        def search(self, *a):
            raise AssertionError("API 결과가 있으면 의미 검색을 하지 않는다")

    def api_search(q, kind):
        yield "A", [hit(1), hit(2)]
        yield "B", [hit(3)]
        yield "C", None  # 늦거나 실패한 API

    events = list(unified_search_stream(MockEmbedding(8), NoRetriever(), MockLLM(), "약", "human", 5, api_search))
    assert [(e["type"], e.get("source")) for e in events] == [
        ("hits", "A"), ("hits", "B"), ("warning", "C"), ("answer", None), ("done", None)]


def test_stream_uses_saved_drugs_first():
    from app.providers.embedding.mock import MockEmbedding
    from app.providers.llm.mock import MockLLM
    from app.schemas.search import SearchHit
    from app.services.search import unified_search_stream

    saved = SearchHit(drug_id=1, kind="human", product_name="약1", section_type="효능",
                      snippet="-", score=1.0, source="t", match="name")

    class Saved:
        def search_by_name(self, *a):
            return [saved]

    def api_search(q, kind):
        raise AssertionError("저장된 약이 있으면 API를 부르지 않는다")

    events = list(unified_search_stream(MockEmbedding(8), Saved(), MockLLM(), "약1", "human", 5, api_search))
    assert [(e["type"], e.get("stage")) for e in events] == [("hits", "db"), ("answer", None), ("done", None)]
