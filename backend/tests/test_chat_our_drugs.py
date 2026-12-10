"""채팅의 '우리 약 정보 검색'이 DB(지원님 약 검색 데이터)와 맞물리는지 — 가짜 검색기·저장소로 확인한다 (DB 없이)."""

from datetime import date

from app.providers.public_data.mock import MockPublicDataClient
from app.rag.retriever import Retriever
from app.schemas.drugs import DrugDetail, DrugSection
from app.schemas.search import SearchHit
from app.services.chat_tools import ToolContext, _find_drugs, get_food_cautions, search_our_drugs

E = "식약처 e약은요"
DUR = "식약처 DUR"
ANIMAL = "농림축산검역본부 동물용의약품 허가"


def _drug(id_, name, kind="human", sections=None, ingredients=(), etc_otc=None):
    return DrugDetail(
        id=id_, kind=kind, product_name=name, company_name="예시제약", ingredients=list(ingredients), etc_otc=etc_otc,
        sections=sections or [], source=E if kind == "human" else ANIMAL, updated_at=date(2026, 1, 1),
    )


def _full(name):
    return [
        DrugSection(section_type=t, body=f"{name} {t} 내용입니다.", source=E)
        for t in ("효능", "사용법", "부작용", "주의사항", "상호작용")
    ]


DRUGS = [
    _drug(101, "우먼스타이레놀정", sections=_full("우먼스타이레놀정")),
    _drug(102, "타이레놀콜드-에스정", sections=_full("타이레놀콜드")),
    _drug(103, "타이레놀정500밀리그람(아세트아미노펜)", sections=_full("타이레놀정"), ingredients=["아세트아미노펜"]),
    # DUR만 있는 전문의약품: 효능(약효 분류)·주의사항뿐
    _drug(
        104, "와파린정2밀리그램",
        sections=[DrugSection(section_type="효능", body="항응고제", source=DUR), DrugSection(section_type="주의사항", body="노인주의", source=DUR)],
        etc_otc="전문의약품",
    ),
    _drug(201, "하트가드플러스츄어블", kind="animal", sections=[DrugSection(section_type="허가정보", body="구분: 동물용의약품.", source=ANIMAL)]),
    _drug(202, "힘백 뉴캣슬 생백신", kind="animal", sections=[DrugSection(section_type="허가정보", body="구분: 동물용의약품.", source=ANIMAL)]),
]
BY_ID = {d.id: d for d in DRUGS}


class FakeRetriever(Retriever):
    """PgVector처럼 제품명에 검색어가 든 약, 그리고 오타 허용으로 걸린 비슷한 이름(엉뚱한 약)도 돌려준다."""

    def search(self, query, query_vector, kind, top_k):
        return self.search_by_name(query, kind, top_k)

    def search_by_name(self, query, kind, top_k):
        hits = [d for d in DRUGS if query.replace(" ", "") in d.product_name.replace(" ", "")]
        if query == "타이레롤":  # 오타 허용(pg_trgm)으로 걸린 약
            hits = [BY_ID[103]]
        return [
            SearchHit(drug_id=d.id, kind=d.kind, product_name=d.product_name, section_type="효능", snippet="", score=1.0, source=E, match="name")
            for d in hits
        ][:top_k]


class FakeRepo:
    def get_drug(self, drug_id):
        return BY_ID.get(drug_id)

    def get_food_cautions(self, drug_id):
        return []

    def search_drugs(self, kind, query):
        return []


def _ctx(search_text, question=None):
    return ToolContext(
        retriever=FakeRetriever(), web=None, label=None, client=MockPublicDataClient(), my_meds=None, profile_id="demo",
        search_text=search_text, query_vector=[], question=question or search_text, last_question=question or search_text,
        drugs=FakeRepo(),
    )


def test_prefers_basic_product_that_starts_with_the_name():
    # '타이레놀'에 우먼스타이레놀정(이름이 가장 짧음)·타이레놀콜드가 아니라 기본 제품이 먼저
    assert [d.id for d in _find_drugs(_ctx("타이레놀"))] == [103, 102, 101]


def test_passes_asked_section_with_label_style_header():
    result = search_our_drugs(_ctx("타이레놀 부작용 알려줘"))
    assert result.observation.splitlines()[0] == f"[{E}] 타이레놀정500밀리그람(아세트아미노펜) (예시제약)"
    assert "- 부작용: 타이레놀정 부작용 내용입니다." in result.observation
    assert "효능" not in result.observation.split("\n- 같은 이름")[0]
    assert [(s.drug_id, s.section_type) for s in result.sources] == [(103, "부작용")]


def test_typo_match_is_not_used_as_evidence():
    # 오타 허용으로 걸린 다른 약으로 답하지 않는다 → 다음 자료(식약처 → 백과사전·이름 제안)로
    assert _find_drugs(_ctx("타이레롤 뭐야")) == []
    assert search_our_drugs(_ctx("타이레롤 뭐야")).observation == ""


def test_moves_on_when_db_lacks_asked_section():
    # DUR만 있는 약에 부작용을 물으면 '없습니다'로 끝내지 않고 식약처 설명서(허가정보)로 넘어간다
    assert search_our_drugs(_ctx("와파린정 부작용")).observation == ""
    # 통째로 물었는데 기본 항목이 3개도 안 돼도 넘어간다
    assert search_our_drugs(_ctx("와파린정 뭐야")).observation == ""


def test_animal_drugs_only_when_asked_or_named():
    # 사람 약 질문에 이름 중간에 '백신'이 든 동물 백신이 걸리지 않는다
    assert _find_drugs(_ctx("백신 부작용")) == []
    # 이름이 질문 낱말로 시작하면 동물용 약이라도 쓴다
    assert [d.id for d in _find_drugs(_ctx("하트가드 뭐야"))] == [201]
    # 동물을 말하면 동물용 약을 찾고, 자료에 효능·부작용이 없다고 적는다
    result = search_our_drugs(_ctx("하트가드", "강아지 하트가드 부작용"))
    assert "허가정보" in result.observation and "효능·용법·부작용 항목이 없습니다" in result.observation
    assert [s.section_type for s in result.sources] == ["허가정보"]


def test_food_cautions_move_on_when_db_has_none():
    # DB 약은 음식 주의 정보를 아직 적재하지 않는다 → '없습니다'로 끝내지 않고 다음 자료로
    assert get_food_cautions(_ctx("타이레놀", "타이레놀이랑 술")).observation == ""


def test_db_tools_run_one_at_a_time_when_drugs_are_searched_together():
    # 여러 약을 스레드로 동시에 찾을 때 우리 DB(요청 하나의 세션)는 한 번에 하나씩만 쓴다
    import threading
    import time
    from concurrent.futures import ThreadPoolExecutor
    from dataclasses import replace

    from app.services.chat import _search_one_drug

    state = {"inside": 0, "max": 0}
    guard = threading.Lock()

    class SlowRetriever(FakeRetriever):
        def search_by_name(self, query, kind, top_k):
            with guard:
                state["inside"] += 1
                state["max"] = max(state["max"], state["inside"])
            time.sleep(0.05)
            with guard:
                state["inside"] -= 1
            return super().search_by_name(query, kind, top_k)

    base = replace(_ctx("타이레놀"), retriever=SlowRetriever())
    with ThreadPoolExecutor(max_workers=3) as pool:
        results = list(pool.map(lambda n: _search_one_drug(base, n, [], n), ["타이레놀", "우먼스타이레놀", "타이레놀콜드"]))

    assert state["max"] == 1
    assert all(steps and steps[0].result.observation for steps in results)
