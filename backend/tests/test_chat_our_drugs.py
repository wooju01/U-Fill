"""채팅의 '우리 약 정보 검색'이 DB(지원님 약 검색 데이터)와 맞물리는지 — 가짜 검색기·저장소로 확인한다 (DB 없이)."""

from datetime import date

from app.providers.public_data.mock import MockPublicDataClient
from app.rag.retriever import Retriever
from app.schemas.drugs import DrugDetail, DrugSection
from app.schemas.search import SearchHit
from app.services.chat_tools import ToolContext, _find_drugs, search_our_drugs

E = "식약처 e약은요"
DUR = "식약처 DUR"
ANIMAL = "농림축산검역본부 동물용의약품 허가"


def _drug(id_, name, kind="human", sections=None, ingredients=(), etc_otc=None, item_code=None):
    return DrugDetail(
        id=id_, kind=kind, product_name=name, company_name="예시제약", ingredients=list(ingredients), etc_otc=etc_otc,
        item_code=item_code,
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
    # 실제 DUR 병용금기를 조회할 약 (함량만 다른 두 제품, 채팅이 저장한 약처럼 성분 칸이 비어 있음)
    _drug(105, "예시응고정10밀리그램(예시반)", item_code="900000001"),
    _drug(106, "예시응고정20밀리그램(예시반)", item_code="900000002"),
    _drug(201, "하트가드플러스츄어블", kind="animal", sections=[DrugSection(section_type="허가정보", body="구분: 동물용의약품.", source=ANIMAL)]),
    _drug(202, "힘백 뉴캣슬 생백신", kind="animal", sections=[DrugSection(section_type="허가정보", body="구분: 동물용의약품.", source=ANIMAL)]),
    # 2글자+제형 매칭용: '추천' 두 글자로 시작하지만 일반 요청말일 수 있음
    _drug(107, "추천과립(갈근탕가천궁신이엑스)", sections=_full("추천과립")),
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
        retriever=FakeRetriever(), web=None, label=None, client=MockPublicDataClient(), my_meds=None, user_id="demo",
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


def test_solid_our_drug_needs_long_or_full_name():
    # 3글자 이상 낱말 매칭만 약으로 본다 — 2글자+제형('추천'→추천과립)은 판단 모델에게 맡긴다
    from app.services.chat_tools.our_drugs import solid_our_drug

    assert solid_our_drug(_ctx("타이레놀 뭐야?"))
    assert solid_our_drug(_ctx("추천과립 뭐야?"))
    assert not solid_our_drug(_ctx("요즘 애니 추천좀"))
    assert not solid_our_drug(_ctx("판콜"))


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



def test_db_tools_run_one_at_a_time_when_drugs_are_searched_together():
    # 여러 약을 스레드로 동시에 찾을 때 우리 DB(요청 하나의 세션)는 한 번에 하나씩만 쓴다
    import threading
    import time
    from concurrent.futures import ThreadPoolExecutor
    from dataclasses import replace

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

    from app.services.chat_tools import run_tool

    base = replace(_ctx("타이레놀"), retriever=SlowRetriever())
    with ThreadPoolExecutor(max_workers=3) as pool:
        results = list(pool.map(lambda n: run_tool("search_our_drugs", replace(base, search_text=n)), ["타이레놀", "우먼스타이레놀", "타이레놀콜드"]))

    assert state["max"] == 1
    assert all(r.observation for r in results)


def test_animal_answer_says_vet(monkeypatch):
    # 동물 이야기거나 동물용 약 자료로 답하면 상담 대상을 수의사로 (스트리밍 문장·최종 답 모두)
    from app.schemas.chat import ChatEvent, ChatMessage, ChatResponse, ChatSource
    from app.services import chat as service
    from app.services.chat import flow  # chat_events가 부르는 _chat_events는 flow 모듈에 있다

    def fake(kind):
        def events(*args, **kwargs):
            yield ChatEvent(type="delta", text="자세한 건 의사나 약사와 상담하세요.")
            src = ChatSource(drug_id=1, kind=kind, product_name="(예시)정", section_type="허가정보", source="s")
            yield ChatEvent(type="done", message="완료", response=ChatResponse(
                reply="자세한 건 의사나 약사와 상담하세요.", sources=[src], emergency=False))
        return events

    def run(question, kind):
        monkeypatch.setattr(flow, "_chat_events", fake(kind))
        return list(service.chat_events(None, None, None, None, [ChatMessage(role="user", content=question)]))

    delta, done = run("강아지 하트가드 뭐야?", "animal")
    assert delta.text == done.response.reply == "자세한 건 수의사와 상담하세요."
    # 질문에 동물이 없어도 동물용 약 자료로 답했으면 최종 답은 수의사
    delta, done = run("하트가드 뭐야?", "animal")
    assert done.response.reply == "자세한 건 수의사와 상담하세요."
    # 사람 약은 그대로
    delta, done = run("타이레놀 뭐야?", "human")
    assert delta.text == done.response.reply == "자세한 건 의사나 약사와 상담하세요."


def test_check_interactions_uses_real_dur_combo_taboos():
    # 실제 DUR 병용금기(지원님 상세 화면과 같은 조회·저장)를 채팅 병용 확인에 쓴다
    from dataclasses import replace

    from app.services.chat_tools import check_interactions

    calls = []

    def combo(drug_id, item_code):
        calls.append(drug_id)
        return [
            {"ingredient": "이트라코나졸", "ingredient_en": None, "reason": "혈중농도가 상승하여 출혈위험 증가", "products": ["(예시)스포정"]},
            {"ingredient": "리토나비르", "ingredient_en": None, "reason": "출혈위험 증가", "products": []},
        ], 2, False

    # 약 하나만 물으면: 함께 쓰면 안 되는 성분 목록 (함량만 다른 두 제품은 하나로 보고 한 번만 조회)
    ctx = replace(_ctx("예시응고정", "예시응고정이랑 같이 먹으면 안 되는 약 있어?"), combo_taboos=combo)
    result = check_interactions(ctx)
    assert "[식약처 DUR 병용금기] 예시응고정 — 함께 쓰면 안 되는 성분 2개" in result.observation
    assert "- 이트라코나졸: 혈중농도가 상승하여 출혈위험 증가" in result.observation
    assert calls == [105]

    # 상대 약이 질문에 있으면(우리 데이터에 없어도) 병용금기 경고 — 부른 이름('예시응고정')으로
    ctx = replace(_ctx("예시응고정", "예시응고정이랑 이트라코나졸 같이 먹어도 돼?"), combo_taboos=combo)
    result = check_interactions(ctx)
    assert "- 병용금기(식약처 DUR): 예시응고정 + 이트라코나졸 (이트라코나졸)" in result.observation
    assert result.warnings and result.warnings[0][1].startswith("예시응고정과 이트라코나졸은 함께 먹으면 안 되는 조합")

    # 금기 목록에 없는 상대는 경고를 지어내지 않는다 (금기 성분 목록과 '목록에 없다고 안전하지 않다'만 넘긴다)
    ctx = replace(_ctx("예시응고정", "예시응고정이랑 아세트아미노펜 같이 먹어도 돼?"), combo_taboos=combo)
    result = check_interactions(ctx)
    assert not result.warnings and "아세트아미노펜" not in result.observation
    assert "이 목록에 없다고 함께 먹어도 안전하다는 뜻은 아닙니다." in result.observation

    # 조회가 실패하면 mock 규칙·설명서로 넘어간다 (오류로 채팅을 멈추지 않음)
    def broken(drug_id, item_code):
        raise RuntimeError("DUR 실패")

    ctx = replace(_ctx("예시응고정", "예시응고정이랑 같이 먹으면 안 되는 약 있어?"), combo_taboos=broken)
    assert check_interactions(ctx).observation == ""
