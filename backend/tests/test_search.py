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
    # AI 설명은 만들지 않는다 (다음 검색이 AI 서버에서 기다리지 않게)
    assert not any(e["type"] == "answer" for e in events)


def test_stream_sends_each_api_result_without_db_search():
    from app.providers.embedding.mock import MockEmbedding
    from app.providers.llm.mock import MockLLM
    from app.schemas.search import SearchHit
    from app.services.search import LATE, unified_search_stream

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
        yield "C", LATE  # 아직 답이 없는 API
        yield "D", None  # 한 번 더 시도해도 실패한 API

    events = list(unified_search_stream(MockEmbedding(8), NoRetriever(), "약", "human", 5, api_search))
    assert [(e["type"], e.get("source")) for e in events] == [
        ("hits", "A"), ("hits", "B"), ("warning", "C"), ("warning", "D"), ("done", None)]
    late, failed = [e["message"] for e in events if e["type"] == "warning"]
    assert "늦어지고 있어요" in late and "한 번 더 시도할게요" in late
    # 이미 끝난 실패는 앞으로 시도한다고 말하지 않는다
    assert "답을 받지 못했어요" in failed and "할게요" not in failed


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

    events = list(unified_search_stream(MockEmbedding(8), Saved(), "약1", "human", 5, api_search))
    assert [(e["type"], e.get("stage")) for e in events] == [("hits", "db"), ("done", None)]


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

    events = list(unified_search_stream(MockEmbedding(8), Saved(), "약1", "human", 5, api_search))
    return [(e["type"], e["hits"][0].source if "hits" in e else None) for e in events], calls


def test_stream_fills_dur_only_drug_from_permit():
    permit = "식약처 의약품 제품 허가정보"
    events, calls = _stream_saved(["식약처 DUR", permit], ["찾음"])
    assert events == [("hits", "식약처 DUR"), ("hits", permit), ("done", None)]
    assert calls == [True]


def test_stream_keeps_dur_result_when_permit_fails():
    from app.services.search import LATE

    for result, warned in (([], False), (None, True), (LATE, True)):  # 없음 / 실패 / 지연
        events, _ = _stream_saved(["식약처 DUR"], result)
        warning = [("warning", None)] if warned else []
        assert events == [("hits", "식약처 DUR"), *warning, ("done", None)]


def test_stream_does_not_fill_drug_with_label():
    events, calls = _stream_saved(["식약처 e약은요"], ["찾음"])
    assert events == [("hits", "식약처 e약은요"), ("done", None)] and calls == []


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
    monkeypatch.setattr(deps, "_name_apis", lambda s, stream=False: {"human": [drug_loader.NameApi(Api(e_drug), "e약은요", "human")], "animal": []})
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


def _stream_with_empty_db(query, kind, efficacy_words=(), top_k=5, broken_ai=False):
    """저장된 정보에 이름이 맞는 약이 없을 때 스트리밍 검색이 무엇을 불렀는지.

    efficacy_words: 저장된 약의 효능 글에 나오는 말. broken_ai: AI 서버(임베딩)가 실패하는지.
    """
    from app.core.exceptions import AppError
    from app.rag.retriever import Retriever as BaseRetriever
    from app.providers.embedding.mock import MockEmbedding
    from app.schemas.search import SearchHit
    from app.services.search import unified_search_stream

    calls = []

    def hit(i, name, match="semantic"):
        return SearchHit(drug_id=i, kind="human", product_name=name, section_type="효능",
                         snippet="속쓰림", score=0.5, source="t", match=match)

    class Retriever(BaseRetriever):
        def search_by_name(self, *a):
            return []

        def search(self, *a):
            calls.append("semantic")
            return [hit(1, "위장정 (예시)"), hit(2, "이름만비슷한정 (예시)", "name"), hit(3, "심장정 (예시)")]

        def is_efficacy_word(self, word):
            return word in efficacy_words

        def search_by_efficacy_words(self, words, limit):
            if not set(words) & set(efficacy_words):
                return []
            calls.extend(words)
            found = [hit(3, "심장정 (예시)", "word"), hit(4, "혈관정 (예시)", "word")]
            return found[:limit]

    def api_search(q, kind):
        calls.append("api")
        yield "A", None  # 응답이 늦은 API

    class Embedder(MockEmbedding):
        def embed(self, texts):
            if broken_ai:
                raise AppError("LLM_TIMEOUT", "AI 서버 응답이 늦습니다.", 504)
            return super().embed(texts)

    events = list(unified_search_stream(Embedder(8), Retriever(), query, kind, top_k, api_search))
    return calls, events


def test_stream_symptom_word_uses_semantic_search_without_api():
    for query in ("속쓰림", "두통", "머리아파", "두통약"):
        calls, events = _stream_with_empty_db(query, "human")
        assert calls == ["semantic"], query
        assert [e["type"] for e in events] == ["hits", "done"]
        assert events[0]["hits"][0].product_name == "위장정 (예시)"


def test_stream_product_names_and_animal_drugs_still_use_name_search():
    # 약 이름·오타·증상 낱말이 들어간 제품명 모양, 그리고 효능 글이 없는 동물용 약
    for query, kind in (("타이레롤", "human"), ("두통싹정", "human"), ("변비엔캡슐", "human"), ("설사", "animal")):
        calls, _ = _stream_with_empty_db(query, kind)
        assert calls == ["api"], query


def test_stream_disease_word_in_efficacy_uses_semantic_search_without_api():
    # 증상 목록에 없는 병 이름도 저장된 약의 효능 글에 나오면 바로 찾는다. '약·치료제'는 떼고 본다
    for query in ("심근경색", "심근경색약", "심근경색치료제"):
        calls, events = _stream_with_empty_db(query, "human", {"심근경색"})
        assert calls == ["심근경색", "semantic"], query
        assert [e.get("stage") for e in events] == ["word", "semantic", None]
        # 그 말이 적힌 약을 AI 서버(임베딩) 전에 먼저 보내고, 뜻이 가까운 약은 그 뒤에. 이름만 비슷한 약은 빼고, 같은 약은 한 번만
        written = ["심장정 (예시)", "혈관정 (예시)"]
        assert [h.product_name for h in events[0]["hits"]] == written
        assert [h.product_name for h in events[1]["hits"]] == [*written, "위장정 (예시)"]


def test_stream_written_drugs_come_before_ai_server():
    # 증상 낱말은 설명서의 말로 바꿔 찾는다
    calls, events = _stream_with_empty_db("머리아파", "human", {"두통"})
    assert calls == ["두통", "semantic"]
    assert [e.get("stage") for e in events] == ["word", "semantic", None]
    # 자리가 다 차면 AI 서버를 부르지 않는다
    calls, events = _stream_with_empty_db("머리아파", "human", {"두통"}, top_k=2)
    assert calls == ["두통"]
    assert [e["type"] for e in events] == ["hits", "done"]
    # AI 서버가 실패해도 먼저 보낸 약은 남는다
    calls, events = _stream_with_empty_db("심근경색", "human", {"심근경색"}, broken_ai=True)
    assert [(e["type"], e.get("stage")) for e in events] == [("hits", "word"), ("error", None), ("done", None)]


def test_stream_word_not_in_efficacy_or_animal_still_asks_api():
    for query, kind in (("없는약이름정", "human"), ("심근경색", "animal"), ("안약", "human")):
        calls, _ = _stream_with_empty_db(query, kind, {"심근경색", "안"})
        assert calls == ["api"], query


def test_efficacy_word_pattern():
    import re

    from app.rag.retriever import PgVectorRetriever

    def found(word, body):
        return bool(re.search(PgVectorRetriever._word_pattern(word), body))

    assert found("심근경색", "이 약은 심근경색, 뇌경색에 사용합니다.")
    assert found("역류성식도염", "위산과다, 역류성 식도염")  # 띄어쓰기는 무시
    assert found("당뇨", "당뇨병에 사용합니다.")
    # 다른 낱말 한가운데에 있는 글자는 아니다
    assert not found("반하", "염증을 수반하는 피부염")
    assert not found("코티손", "하이드로코티손")
    assert not found("a.c", "abc")


def test_is_symptom_word():
    from app.services.search import is_symptom_word

    yes = ("속쓰림", "속쓰려요", "코막힘", "소화불량", "가려움증", "불면증", "어지러워요", "감기몸살", "생리통약")
    no = ("타이레놀", "게보린", "콜대원", "감기싹시럽", "무좀엔크림", "기침콜정", "없는약이름정", "약", "")
    assert [q for q in yes if not is_symptom_word(q)] == []
    assert [q for q in no if is_symptom_word(q)] == []


def _failing(times, result):
    """처음 times번은 실패하고 그다음부터 result를 돌려주는 조회와, 부른 기록."""
    from app.core.exceptions import AppError

    calls = []

    def find(name):
        calls.append(name)
        if len(calls) <= times:
            raise AppError("PUBLIC_API_ERROR", "허가정보 조회 실패", 502)
        return result

    return find, calls


def test_stream_retries_failed_api_only_once(monkeypatch, caplog):
    drug = _fetched("7", "다시찾은정 (예시)")
    permit, calls = _failing(1, [drug])
    search = _search_with_fake_apis(monkeypatch, e_drug=lambda n: [], permit=permit)
    assert [h.drug_id for h in list(search("다시찾은정", "human"))[0][1]] == [7]
    assert len(calls) == 2

    permit, calls = _failing(9, [])
    search = _search_with_fake_apis(monkeypatch, e_drug=lambda n: [], permit=permit)
    assert list(search("계속실패정", "human"))[0][1] is None
    assert len(calls) == 2  # 처음 + 다시 한 번
    # 로그는 한 줄씩, traceback 없이
    assert caplog.records and all(r.exc_info is None and "\n" not in r.getMessage() for r in caplog.records)


def test_stream_late_api_is_retried_and_saved_in_background(monkeypatch, caplog):
    import threading
    from types import SimpleNamespace

    from fastapi import BackgroundTasks

    from app import dependencies as deps
    from app.core.exceptions import AppError
    from app.providers.drug_label.mfds import PERMIT_SOURCE
    from app.services.search import LATE

    class FakeSession:
        def __enter__(self):
            return self

        def __exit__(self, *a):
            return False

    for second_ok in (True, False):
        caplog.clear()
        release, calls, tasks = threading.Event(), [], []

        def permit(name):
            calls.append(name)
            if len(calls) == 1:
                release.wait(5)  # 화면이 기다리는 시간보다 늦다가 시간 초과
            if len(calls) == 1 or not second_ok:
                raise AppError("PUBLIC_API_ERROR", "허가정보 조회 실패", 502)
            return [_fetched("7", "늦은정 (예시)")]

        monkeypatch.setattr(BackgroundTasks, "add_task", lambda self, fn, *a: tasks.append((fn, a)))
        monkeypatch.setattr(deps, "STREAM_API_TIMEOUT", 0.05)
        monkeypatch.setattr(deps, "get_sessionmaker", lambda: FakeSession)
        search = _search_with_fake_apis(monkeypatch, e_drug=lambda n: [], permit=permit)
        try:
            assert list(search("늦은정", "human"))[0] == (PERMIT_SOURCE, LATE)
        finally:
            release.set()
        (fn, args), = tasks
        fn(*args)
        assert len(calls) == 2
        cached = deps._stream_cache.get((PERMIT_SOURCE, "늦은정"))
        assert ([h.drug_id for h in cached[1]] if cached else None) == ([7] if second_ok else None)
        assert all(r.exc_info is None for r in caplog.records)


def test_stream_clients_do_not_retry_inside(monkeypatch):
    """다시 시도가 겹쳐 세 번 이상 부르지 않게, 두 번이 뒤에서 기다리는 시간 안에 끝나게."""
    from app import dependencies as deps
    from app.core.config import Settings

    settings = Settings(
        REQUEST_TIMEOUT_SECONDS=120, E_DRUG_API_URL="http://e", DATA_GO_KR_API_KEY="k", DUR_API_URL="http://d",
        DUR_API_KEY="k", ANIMAL_API_URL="http://a", ANIMAL_API_KEY="k",
    )
    apis = deps._name_apis(settings, stream=True)
    e_drug, dur = apis["human"]
    animal = apis["animal"][0]
    assert dur.quick.client.retries == 1 and animal.api.retries == 0
    for client in (e_drug.api, dur.quick.client, animal.api):
        assert client.timeout * 2 < deps.LATE_API_WAIT
    # 약 봉투 분석이 쓰는 조회와 DUR 상세 채우기는 그대로
    assert dur.api.timeout == 120 and dur.api.retries == 4
    before = deps._name_apis(settings)
    assert before["human"][1].quick.client.retries == 4 and before["animal"][0].api.retries == 3
    assert before["human"][0].api.timeout == 120


def test_failure_log_is_short_for_api_errors_only(caplog):
    from concurrent.futures import TimeoutError as FuturesTimeout

    from app.core.exceptions import AppError
    from app.dependencies import _warn_failure

    _warn_failure("실패", AppError("PUBLIC_API_ERROR", "DUR API 호출 실패: ReadTimeout", 502))
    _warn_failure("실패", FuturesTimeout())
    _warn_failure("실패", KeyError("코드 버그"))
    assert [r.getMessage() for r in caplog.records] == ["실패 (DUR API 호출 실패: ReadTimeout)", "실패 (시간 초과)", "실패"]
    assert [bool(r.exc_info) for r in caplog.records] == [False, False, True]


def test_parse_animal_query():
    import re

    from app.rules.animal_query import SPECIES, parse_animal_query

    q = parse_animal_query("고양이 구내염 약")
    assert q.words == ["구내염"] and q.species == SPECIES["고양이"]
    assert parse_animal_query("강아지가 구내염이 있을 때").words == ["구내염"]
    assert parse_animal_query("프론트라인 플러스").species is None
    # 닭 병 '뉴캣슬'은 고양이가 아니고, 한 글자 동물 이름은 다른 낱말에 걸리지 않는다
    assert not re.search(SPECIES["고양이"], "닭 뉴캣슬병 백신")
    assert re.search(SPECIES["고양이"], "애드보킷캣")
    assert not re.search(SPECIES["소"], "효소제 소화제")
    assert not re.search(SPECIES["개"], "이지개선액")


def test_stream_animal_sentence_does_not_fill_with_unrelated_drugs():
    from app.rag.retriever import Retriever as BaseRetriever
    from app.providers.embedding.mock import MockEmbedding
    from app.schemas.search import SearchHit
    from app.services.search import ANIMAL_NO_EFFICACY, unified_search_stream

    def hit(name, score, match):
        return SearchHit(drug_id=1, kind="animal", product_name=name, section_type="허가정보",
                         snippet="성분", score=score, source="t", match=match)

    class Retriever(BaseRetriever):
        def search(self, *a):
            raise AssertionError("동물용 약은 의미 검색을 하지 않는다")

        def search_by_name(self, query, *a):
            return [hit("고양이 물티슈 (예시)", 0.5, "name")] if "고양이" in query else [hit("프론트정 플러스 (예시)", 0.8, "name")]

        def search_animal_words(self, query, limit):
            return [hit("고양이백신 (예시)", 1.0, "word")] if query.words == ["백신"] else []

    def names(q):
        events = list(unified_search_stream(MockEmbedding(8), Retriever(), q, "animal", 5, None))
        assert [e["type"] for e in events] == ["hits", "warning", "done"]
        assert events[1]["message"] == ANIMAL_NO_EFFICACY
        return [h.product_name for h in events[0]["hits"]]

    assert names("고양이 구내염") == []
    assert names("고양이 백신") == ["고양이백신 (예시)"]
    assert names("프론트정 플러쓰") == ["프론트정 플러스 (예시)"]  # 제품명 오타


def test_animal_class_ingredients():
    import re

    from app.rules.animal_classes import class_ingredients
    from app.rules.animal_query import parse_animal_query

    def has(word, ingredient):
        return bool(re.search(class_ingredients(word), ingredient))

    for name in ("아목시실린", "엔로플록사신", "독시싸이클린", "린코마이신", "플로르페니콜", "설파디아진", "세프티오퍼"):
        assert has("항생제", name), name
    # 이름이 비슷해도 항생제가 아닌 것
    for name in ("밀베마이신 옥심", "살리노마이신나트륨", "설파믹산", "아세프로마진", "비타민 E"):
        assert not has("항생제", name), name
    assert has("구충제", "밀베마이신 옥심") and has("구충제", "프라지퀀텔") and has("항콕시듐제", "톨트라주릴")
    assert has("소염제", "멜록시캄") and has("소염제", "덱사메타손") and not has("소염진통제", "덱사메타손")
    assert class_ingredients("항생제를") and class_ingredients("타이레놀") is None
    q = parse_animal_query("고양이 항생제 추천")
    assert q.species and not q.words and len(q.classes) == 1


def test_stream_animal_class_and_ingredient_do_not_call_api():
    from app.rag.retriever import Retriever as BaseRetriever
    from app.schemas.search import SearchHit
    from app.services.search import ANIMAL_BY_CLASS, unified_search_stream

    def hit(i, match):
        return SearchHit(drug_id=i, kind="animal", product_name=f"약{i} (예시)", section_type="허가정보",
                         snippet="성분", score=1.0, source="t", match=match)

    class Retriever(BaseRetriever):
        def search(self, *a):
            raise AssertionError("동물용 약은 의미 검색을 하지 않는다")

        def search_by_name(self, *a):
            return [hit(1, "name")]

        def search_animal_words(self, query, limit):
            return [hit(1, "word"), hit(2, "word"), hit(3, "word")][:limit]

    def api(*a):
        raise AssertionError("저장된 약이 있으면 공공 API를 부르지 않는다")

    def run(q, top_k=5):
        return list(unified_search_stream(None, Retriever(), q, "animal", top_k, api))

    events = run("항생제")
    assert [h.drug_id for h in events[0]["hits"]] == [1, 2, 3]  # 제품명이 맞는 약 먼저, 같은 약은 한 번만
    assert events[1]["message"] == ANIMAL_BY_CLASS
    assert run("항생제", top_k=2)[1]["message"].startswith("맞는 약이 많아 2개까지만")
    assert [e["type"] for e in run("멜록시캄")] == ["hits", "done"]


def test_phrase_words():
    from app.rules.search_phrases import phrase_words

    found = {
        "차만 타면 속이 울렁거려요": "멀미", "버스 타면 자꾸 토할 것 같아요": "멀미", "속이 메스꺼워요 배를 오래 탔더니": "멀미",
        "이가 욱신거려서 못 참겠어요": "치통", "어금니가 쑤셔요": "치통", "생리할 때 배가 너무 아파요": "생리통",
        "발가락 사이가 가렵고 껍질이 벗겨져요": "무좀", "허리를 삐끗해서 아파요": "염좌", "혈압이 높아서 먹는 약": "고혈압",
    }
    assert {q: (phrase_words(q) or [""])[0] for q in found} == found
    others = [
        "배가 타는 듯이 아프고 토할 것 같아요", "배 타는 듯이 아프고 토할 것 같아요", "차를 마시면 속이 쓰려요", "아이가 아파요",
        "머리가 어지러워요", "혈압이 낮아서 어지러워요", "저혈압이 높은 편", "생리가 늦어져요", "생리식염수로 배 허리 아픈 곳",
        "혈압이 높으면 먹으면 안 되는 약", "감기약 먹고 차 타도 되나요 어지러운데", "속이 쓰릴 때 먹는 약", "타이레놀",
    ]
    assert [q for q in others if phrase_words(q)] == []


def test_stream_phrase_sentence_finds_written_drugs_first():
    calls, events = _stream_with_empty_db("차만 타면 속이 울렁거려요", "human", efficacy_words=("멀미",))
    assert [e["stage"] for e in events if e["type"] == "hits"][0] == "word"
    assert calls == ["멀미", "semantic"]
