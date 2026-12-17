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


def _stream_saved(sources, permit_result):
    """저장된 약(출처 순서대로 검색할 때마다 하나씩)을 스트리밍 검색한 이벤트와, API를 부른 방식."""
    from app.providers.embedding.mock import MockEmbedding
    from app.providers.llm.mock import MockLLM
    from app.schemas.search import SearchHit
    from app.services.search import unified_search_stream

    calls = []
    left = list(sources)

    class Saved:
        def search_by_name(self, *a):
            return [SearchHit(drug_id=1, kind="human", product_name="약1", section_type="효능",
                              snippet="-", score=1.0, source=left.pop(0), match="name")]

    def api_search(q, kind, permit_only=False):
        calls.append(permit_only)
        yield "식약처 의약품 제품 허가정보", permit_result

    events = list(unified_search_stream(MockEmbedding(8), Saved(), MockLLM(), "약1", "human", 5, api_search))
    return [(e["type"], e["hits"][0].source if "hits" in e else None) for e in events], calls


def test_stream_fills_dur_only_drug_from_permit():
    permit = "식약처 의약품 제품 허가정보"
    events, calls = _stream_saved(["식약처 DUR", permit], ["찾음"])
    assert events == [("hits", "식약처 DUR"), ("hits", permit), ("answer", None), ("done", None)]
    assert calls == [True]


def test_stream_keeps_dur_result_when_permit_fails():
    for result in ([], None):  # 없음 / 실패·지연
        events, _ = _stream_saved(["식약처 DUR"], result)
        assert events == [("hits", "식약처 DUR"), ("answer", None), ("done", None)]


def test_stream_does_not_fill_drug_with_label():
    events, calls = _stream_saved(["식약처 e약은요"], ["찾음"])
    assert events == [("hits", "식약처 e약은요"), ("answer", None), ("done", None)] and calls == []


def _search_with_fake_apis(monkeypatch, *, e_drug, permit):
    """api_search_dep를 가짜 API로 돌린다. e_drug·permit: 검색어를 받아 찾은 약 목록을 돌려주는 함수."""
    from types import SimpleNamespace

    from fastapi import BackgroundTasks

    from app import dependencies as deps
    from app.core.config import Settings
    from app.providers.drug_label.mfds import PERMIT_SOURCE
    from app.services import drug_loader

    class Api:
        def __init__(self, find):
            self.search_by_name = lambda name, limit=30: find(name)

    def fake_save(na, fetched, repo):
        return [(d, int(d.item_code)) for d in fetched], []

    monkeypatch.setattr(deps, "_stream_cache", {})
    monkeypatch.setattr(deps, "db_session_dep", lambda: iter([SimpleNamespace(rollback=lambda: None)]))
    monkeypatch.setattr(deps, "SqlDrugsRepository", lambda session: None)
    monkeypatch.setattr(drug_loader, "save_fetched", fake_save)
    monkeypatch.setattr(deps, "_name_apis", lambda s: {"human": [drug_loader.NameApi(Api(e_drug), "e약은요", "human")], "animal": []})
    monkeypatch.setattr(deps, "_permit_apis", lambda s: [drug_loader.NameApi(Api(permit), PERMIT_SOURCE, "human")])
    return next(deps.api_search_dep(BackgroundTasks(), Settings(MOCK_DRUG_DB=False)))


def _fetched(code, name):
    from app.providers.public_data.e_drug import FetchedDrug

    return FetchedDrug(item_code=code, product_name=name, company_name=None, image_url=None, updated_at=None)


def test_stream_uses_permit_first(monkeypatch):
    calls = []

    def permit(name):
        calls.append(name)
        return [_fetched("7", "허가정보에만있는정 (예시)")]

    def e_drug(name):
        raise AssertionError("허가정보에서 찾았으면 e약은요·DUR을 부르지 않는다")

    search = _search_with_fake_apis(monkeypatch, e_drug=e_drug, permit=permit)
    found = list(search("허가정보에만있는정", "human"))
    assert [(source, [h.drug_id for h in hits]) for source, hits in found] == [
        ("식약처 의약품 제품 허가정보", [7])]
    assert calls == ["허가정보에만있는정"]
    # 동물용 약을 고르면 사람 약 허가정보는 찾지 않는다
    assert list(search("다른이름정", "animal")) == [] and len(calls) == 1


def test_stream_falls_back_when_permit_finds_nothing_or_fails(monkeypatch):
    def broken(name):
        raise RuntimeError("허가정보 API 오류")

    for permit, first in ((lambda n: [], []), (broken, None)):
        search = _search_with_fake_apis(monkeypatch, e_drug=lambda n: [_fetched("1", "약1 (예시)")], permit=permit)
        found = list(search("약일", "human"))
        assert found[0] == ("식약처 의약품 제품 허가정보", first)
        assert found[1][0] == "e약은요" and [h.drug_id for h in found[1][1]] == [1]


def test_stream_empty_permit_result_is_not_cached(monkeypatch):
    answers = [[], [_fetched("7", "늦게찾은정 (예시)")]]
    search = _search_with_fake_apis(monkeypatch, e_drug=lambda n: [], permit=lambda n: answers.pop(0))
    assert list(search("늦게찾은정", "human"))[0][1] == []
    # 빈 결과는 조회 실패일 수 있어 다음 검색에서 다시 찾는다
    assert [h.drug_id for h in list(search("늦게찾은정", "human"))[0][1]] == [7]


def test_permit_embeds_efficacy_only_but_saves_all():
    from dataclasses import replace

    from app.providers.drug_label.mfds import PERMIT_SOURCE
    from app.providers.embedding.mock import MockEmbedding
    from app.schemas.drugs import DrugSection
    from app.services.drug_loader import NameApi, embed_and_save

    saved = []

    class Repo:
        def save_drug(self, kind, fetched, source, chunks):
            saved.append((len(fetched.sections), {c.section_type for c in chunks}))

        def commit(self):
            pass

    sections = [DrugSection(section_type=t, body="내용이에요.", source=PERMIT_SOURCE) for t in ("효능", "부작용", "주의사항")]
    drug = replace(_fetched("1", "약1 (예시)"), sections=sections)
    waited = []
    embed_and_save([(drug, NameApi(None, PERMIT_SOURCE, "human"))], MockEmbedding(8), Repo(), lambda: waited.append(1))
    assert saved == [(3, {"효능"})] and waited == [1]
