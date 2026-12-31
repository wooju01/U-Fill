"""증상으로 약 찾기의 C 방식 (AI 질문 정리 → 우리 DB 그 항목 → 리랭커) — 가짜 부품으로 확인."""

from dataclasses import replace

from app.core.exceptions import AppError
from app.schemas.search import SearchHit
from app.services.chat_tools.base import ToolContext, ToolResult
from app.services.chat_tools.symptom import _c_find, _c_plan


class _LLM:
    def __init__(self, plan):
        self.plan = plan

    def chat_json(self, *args, **kwargs):
        return self.plan

    chat_json_think = chat_json
    chat_json_plan = chat_json


class _Embed:
    def embed(self, texts):
        return [[0.0] for _ in texts]


class _Retriever:
    def __init__(self, hits):
        self.hits = hits
        self.otc_only = None

    def search_section(self, vector, section, limit, otc_only=False, efficacy_words=()):
        self.otc_only = otc_only
        self.section = section
        self.efficacy_words = list(efficacy_words)
        return self.hits


class _Drugs:
    def get_drug(self, drug_id):
        return None


class _KwReranker:
    """찾을 말이 글에 있으면 1점, 없으면 0점. 받은 질문을 남긴다."""

    def __init__(self, keyword, scores=None):
        self.keyword, self.scores, self.queries = keyword, scores, []

    def rerank(self, query, docs):
        self.queries.append(query)
        if self.scores is not None:
            return self.scores[: len(docs)]
        return [1.0 if self.keyword and self.keyword in d else 0.0 for d in docs]


class _FailReranker:
    def rerank(self, query, docs):
        raise AppError("LLM_TIMEOUT", "시간 초과", 504)


def _hit(name: str, body: str) -> SearchHit:
    return SearchHit(drug_id=len(name), kind="human", product_name=name, section_type="효능",
                     snippet=body, score=0.5, source="식약처 e약은요")


def _ctx(plan, hits, reranker=None) -> ToolContext:
    return ToolContext(
        retriever=_Retriever(hits), web=None, label=None, client=None, my_meds=None, user_id="1",
        search_text="두통", query_vector=[], question="머리 아파", last_question="머리 아파",
        drugs=_Drugs(), llm=_LLM(plan), embedder=_Embed(),
        reranker=reranker or _KwReranker((plan or {}).get("keywords", "")),
    )


def test_c_finds_drugs_by_section_and_reranker():
    hits = [_hit("코감기정(예시)", "이 약은 콧물에 사용합니다."), _hit("두통정(예시)", "이 약은 두통에 사용합니다.")]
    result = _c_find(_ctx({"kind": "symptom", "keywords": "두통", "form": ""}, hits), "머리 아파")
    assert isinstance(result, ToolResult)
    assert result.drug_names == ("두통정(예시)",)  # 리랭커 점수 0인 약은 뺌
    assert "'두통'과 잘 맞는 약" in result.observation
    assert result.sources[0].product_name == "두통정(예시)"


def test_c_sends_reranker_a_phrase_and_drops_far_below_top():
    # 리랭커에는 낱말 하나가 아니라 '○○에 쓰는 약'으로 보내고, 증상 질문은 1등 점수의 70% 밑은 뺀다 (2026-12-23 시험 —
    # 실측: '불면에 쓰는 약' 1등 0.888, 카페인 약 '졸음에 사용' 0.532)
    hits = [_hit("수면정(예시)", "불면증에 사용"), _hit("보조정(예시)", "진정에 사용"), _hit("각성정(예시)", "졸음에 사용")]
    reranker = _KwReranker("", scores=[0.888, 0.78, 0.532])
    result = _c_find(_ctx({"kind": "symptom", "keywords": "불면", "form": ""}, hits, reranker), "잠이 안 와")
    assert reranker.queries == ["불면에 쓰는 약"]
    assert result.drug_names == ("수면정(예시)", "보조정(예시)")

    reranker = _KwReranker("", scores=[0.9])
    _c_find(_ctx({"kind": "side_effect", "keywords": "졸림", "form": ""}, hits[:1], reranker), "졸린 약")
    assert reranker.queries == ["졸림"]  # 부작용은 낱말 그대로 (2026-12-23 되돌림)


def test_c_falls_back_when_top_score_is_tiny():
    hits = [_hit("수면정(예시)", "불면증에 사용")]
    plan = {"kind": "symptom", "keywords": "불면", "form": ""}
    assert _c_find(_ctx(plan, hits, _KwReranker("", scores=[0.005])), "잠이 안 와") is None


def test_c_evidence_is_one_line_of_names():
    # 근거는 원문 목록 대신 약 이름 한 줄 — AI 답이 약마다 효능을 쓰므로 같은 약이 두 번 보이지 않게 (2026-12-23 사용자 결정 B)
    hits = [_hit("두통정(예시)", "이 약은 두통에 사용합니다."), _hit("머리정(예시)", "이 약은 두통, 치통에 사용합니다.")]
    result = _c_find(_ctx({"kind": "symptom", "keywords": "두통", "form": ""}, hits), "머리 아파")
    assert "**근거**" in result.appendix and "**두통정(예시)**, **머리정(예시)**" in result.appendix
    assert "효능 원문:" not in result.appendix
    assert "약사나 의사에게 꼭 확인하세요" not in result.appendix  # 끝 안내는 AI가 쓴다 (2026-12-23 시험)


def test_compact_code_lists_reads_one_line_evidence():
    from app.rules.chat_guard import compact_code_lists

    text = ("두통약이에요.\n\n**근거** 우리 약 데이터에서 효능 글이 '두통'과 잘 맞는 약이에요: **세토펜정(아세트아미노펜)**, "
            "**게보린정**. 효능 원문은 근거 카드를 누르면 볼 수 있어요.\n\n**고른 기준** …")
    assert compact_code_lists(text) == "두통약이에요.\n\n[앞 답에서 보여 준 약: 세토펜정(아세트아미노펜), 게보린정]"


def test_c_does_not_search_for_food_or_emergency():
    for kind in ("food", "emergency", "previous", "drug", "none"):
        result = _c_find(_ctx({"kind": kind, "keywords": "", "form": ""}, []), "삼겹살 먹어도 돼?")
        assert result is not None and "찾지 않았음" in result.observation
        assert not result.drug_names


def test_c_interaction_without_medicine_word_becomes_food():
    # (2026-12-30) 약 종류를 채운 병용인데 질문에 약을 가리키는 말이 없으면 food (실측: '머리가 아픈데 술 마시면 괜찮겠지')
    plan = {"kind": "interaction", "keywords": "술", "form": "", "drug_type": "두통"}
    ctx = replace(_ctx(plan, []), last_question="머리가 아픈데 술좀 마시면 괜찮겠지")
    assert _c_plan(ctx).kind == "food"
    assert "찾지 않았음" in _c_find(ctx, "머리가 아픈데 술좀 마시면 괜찮겠지").observation
    # 두통약·진통제처럼 약을 말했으면 그대로 병용
    for q in ("두통약 먹은 날 술 마셔도 돼?", "진통제 먹고 맥주 마셔도 돼?"):
        ctx = replace(_ctx(plan, []), last_question=q)
        assert _c_plan(ctx).kind == "interaction"


def test_c_plan_cleans_values_without_schema():
    # (2026-12-30) 어댑터 요청은 형식 강제 없이 받으므로 칸 값을 코드가 거른다: 목록 밖 제형은 빈칸, 목록 찾을 말은 쉼표로
    plan = {"kind": "symptom", "keywords": ["두통", "발열"], "form": "먹는", "drug_type": None}
    got = _c_plan(_ctx(plan, []))
    assert (got.kind, got.keywords, got.form, got.drug_type) == ("symptom", "두통, 발열", "", "")
    assert _c_plan(_ctx({"kind": "symptom", "keywords": "기침", "form": "어린이"}, [])).form == "어린이"
    assert _c_plan(_ctx({"kind": "모름", "keywords": "기침"}, [])) is None  # 목록 밖 종류는 질문 정리 실패


def test_mentions_medicine():
    from app.rules.symptoms import mentions_medicine
    assert mentions_medicine("감기약 먹고 소주") and mentions_medicine("약 먹고 술") and mentions_medicine("수면제랑 술")
    assert not mentions_medicine("머리 아픈데 술") and not mentions_medicine("약국 가기 전에 맥주") and not mentions_medicine("약간 어지러운데 와인")


def test_c_falls_back_when_nothing_matches_or_fails():
    hits = [_hit("코감기정(예시)", "이 약은 콧물에 사용합니다.")]
    plan = {"kind": "symptom", "keywords": "두통", "form": ""}
    assert _c_find(_ctx(plan, hits), "머리 아파") is None  # 리랭커 1등이 기준선 밑
    assert _c_find(_ctx(plan, hits, _FailReranker()), "머리 아파") is None  # 리랭커 실패
    assert _c_find(_ctx(None, hits), "머리 아파") is None  # AI 형식 오류


def test_c_filters_by_form():
    hits = [_hit("가려움정(예시)", "가려움에 사용"), _hit("가려움연고(예시)", "가려움에 사용")]
    result = _c_find(_ctx({"kind": "symptom", "keywords": "가려움", "form": "바르는"}, hits), "바르는 약")
    assert result.drug_names == ("가려움연고(예시)",)


def test_efficacy_quote_skips_list_number():
    # 허가정보 효능은 번호 목록 — '1.'만 남지 않고 첫 항목을 보여 준다 (2026-12-22 실측: 시네츄라시럽 '“1.”')
    from app.rules.symptoms import SymptomDrug, efficacy_quote

    drug = SymptomDrug("시네츄라시럽", "1. 다음 질병으로 인한 기침, 가래 : 급성 상기도 감염\n2. 급성 기관지염")
    assert efficacy_quote(drug) == "다음 질병으로 인한 기침, 가래 : 급성 상기도 감염"
    assert efficacy_quote(SymptomDrug("가", "이 약은 두통에 사용합니다. 다른 문장.")) == "이 약은 두통에 사용합니다."


def test_emergency_numbers_pass_number_check_but_doses_do_not():
    from app.rules.chat_guard import ungrounded_numbers

    assert ungrounded_numbers("바로 119에 전화하세요.", "자료") == ()
    assert ungrounded_numbers("한 번에 500mg 드세요.", "자료") == ("500",)


def test_thought_leak_is_english_only_line():
    from app.rules.chat_guard import is_thought_leak

    assert is_thought_leak("- Did I use only the provided info")
    assert is_thought_leak("*Wait, the prompt says if the user asked")
    assert not is_thought_leak("탁센은 NSAIDs 계열이에요")
    assert not is_thought_leak("NSAIDs")


def test_compact_code_lists_keeps_only_drug_names():
    # 대화 기록의 코드 목록은 약 이름 한 줄로 — AI가 근거 목록 모양을 베끼지 않게 (2026-12-22)
    from app.rules.chat_guard import compact_code_lists

    symptom = (
        "두통약이에요.\n\n**근거** 우리 약 데이터에서 …\n- **세토펜정(아세트아미노펜)** — 효능 원문: “x”\n"
        "- **게보린정** — 효능 원문: “y”\n\n**고른 기준** …\n\n어떤 약이 맞는지 …"
    )
    assert compact_code_lists(symptom) == "두통약이에요.\n\n[앞 답에서 보여 준 약: 세토펜정(아세트아미노펜), 게보린정]"
    record = (
        "최근 기록이에요.\n\n**2026년 12월 11일에 받은 약**\n- **클래신정** — 감염증\n\n"
        "**2026년 11월 20일에 받은 약**\n- **자낙스정** · 마약류(향정신성의약품) — 불안\n\n그 전 3일치 기록은 '내 정보'에서 볼 수 있어요."
    )
    assert compact_code_lists(record) == (
        "최근 기록이에요.\n\n[앞 답에서 보여 준 내 약 — 2026년 12월 11일: 클래신정 / 2026년 11월 20일: 자낙스정(마약류)]"
    )
    assert compact_code_lists("목록 없는 답") == "목록 없는 답"


def test_c_symptom_search_asks_only_otc_drugs():
    # (2026-12-23) 증상에 먹을 약은 일반의약품만 찾는다. 부작용 질문('졸린 약 뭐 있어?')은 모든 약
    hits = [_hit("두통정(예시)", "이 약은 두통에 사용합니다.")]
    ctx = _ctx({"kind": "symptom", "keywords": "두통", "form": ""}, hits)
    _c_find(ctx, "머리 아파")
    assert ctx.retriever.otc_only is True
    ctx = _ctx({"kind": "side_effect", "keywords": "졸음", "form": ""}, hits)
    _c_find(ctx, "졸린 약 뭐 있어?")
    assert ctx.retriever.otc_only is False


def test_previous_names_read_from_code_list():
    # '그중에 …' 비교 질문: 앞 답에 코드가 붙인 근거 목록(새 한 줄·예전 원문 목록 모두)에서 약 이름을 읽는다 (2026-12-23)
    from app.services.chat.flow import _previous_names

    new = "명치가 쓰리시군요.\n\n**근거** 우리 약 데이터에서 효능 글이 '속쓰림'과 잘 맞는 약이에요: **에스코판정**, **자니틴정(니자티딘)**. …"
    old = "답\n\n**근거** …\n- **에스코판정** — 효능 원문: “x”\n- **위스타산** — 효능 원문: “y”"
    assert _previous_names(new) == ["에스코판정", "자니틴정(니자티딘)"]
    assert _previous_names(old) == ["에스코판정", "위스타산"]
    assert _previous_names("그냥 답이에요.") == []


def test_previous_drugs_result_gives_every_drug():
    # 우리 약 검색은 첫 약 하나만 넘겨 비교를 못 했음(실측 chat-1150) → 앞 답의 약마다 요점을 넘긴다
    from datetime import date

    from app.schemas.drugs import DrugDetail, DrugSection
    from app.services.chat_tools.our_drugs import previous_drugs_result

    def drug(i, name, side):
        return DrugDetail(id=i, kind="human", product_name=name, source="식약처 e약은요", updated_at=date(2026, 1, 1),
                          sections=[DrugSection(section_type="효능", body="속쓰림에 사용합니다.", source="식약처 e약은요"),
                                    DrugSection(section_type="부작용", body=side, source="식약처 e약은요")])

    drugs = {1: drug(1, "가정(예시)", "변비가 생길 수 있습니다."), 2: drug(2, "나정(예시)", "설사가 생길 수 있습니다.")}

    class Retriever:
        def search_by_name(self, query, kind, top_k):
            return [SearchHit(drug_id=d.id, kind="human", product_name=d.product_name, section_type="효능",
                              snippet="", score=1.0, source="식약처 e약은요") for d in drugs.values() if d.product_name == query]

    class Repo:
        def get_drug(self, drug_id):
            return drugs.get(drug_id)

    ctx = ToolContext(
        retriever=Retriever(), web=None, label=None, client=None, my_meds=None, user_id="1",
        search_text="", query_vector=[], question="", last_question="", drugs=Repo(),
    )
    result = previous_drugs_result(ctx, ["가정(예시)", "나정(예시)", "없는정"])
    assert "[가정(예시)]" in result.observation and "변비" in result.observation
    assert "[나정(예시)]" in result.observation and "설사" in result.observation
    assert "[없는정] 우리 약 데이터에서 찾지 못함" in result.observation
    assert {s.product_name for s in result.sources} == {"가정(예시)", "나정(예시)"}


def test_previous_drugs_result_gives_usage_and_split_cautions():
    # '그중에 아이도 먹을 수 있는 건?' — 나이 기준은 사용법에만 있어 넘긴다, 주의사항은 금지·상의로 나눠 자르지 않음 (2026-12-24)
    from datetime import date

    from app.schemas.drugs import DrugDetail, DrugSection
    from app.services.chat_tools.our_drugs import previous_drugs_result

    caution = "만 7세 이하의 어린이는 복용하지 마십시오. " + "가" * 300 + ". 이 약을 복용하기 전에 임부는 의사와 상의하십시오."
    d = DrugDetail(id=1, kind="human", product_name="가정(예시)", source="식약처 e약은요", updated_at=date(2026, 1, 1),
                   sections=[DrugSection(section_type="효능", body="설사에 사용합니다.", source="식약처 e약은요"),
                             DrugSection(section_type="사용법", body="만 15세 이상 1회 2정, 만 8세 이상~15세 미만 1회 1정 복용합니다.",
                                         source="식약처 e약은요"),
                             DrugSection(section_type="주의사항", body=caution, source="식약처 e약은요")])

    class Retriever:
        def search_by_name(self, query, kind, top_k):
            return [SearchHit(drug_id=1, kind="human", product_name="가정(예시)", section_type="효능",
                              snippet="", score=1.0, source="식약처 e약은요")]

    class Repo:
        def get_drug(self, drug_id):
            return d

    ctx = ToolContext(
        retriever=Retriever(), web=None, label=None, client=None, my_meds=None, user_id="1",
        search_text="", query_vector=[], question="", last_question="", drugs=Repo(),
    )
    obs = previous_drugs_result(ctx, ["가정(예시)"]).observation
    assert "- 사용법: 만 15세 이상 1회 2정, 만 8세 이상~15세 미만 1회 1정 복용합니다." in obs
    assert "- 주의사항(먹으면 안 되는 사람):" in obs and "만 7세 이하" in obs
    assert "- 주의사항(먹기 전에 상의할 사람): 이 약을 복용하기 전에 임부는 의사와 상의하십시오." in obs  # 뒤쪽도 잘리지 않음


def test_c_side_effect_of_a_drug_type_searches_only_that_type():
    # '콧물약 먹으면 졸려?' → 효능에 '콧물'이 적힌 약 중에서 졸음 부작용 (2026-12-23 — 칸이 없어 DB 전체에서 찾아 수면제가 나왔음)
    hits = [_hit("코감기정(예시)", "졸음이 나타날 수 있습니다.")]
    ctx = _ctx({"kind": "side_effect", "keywords": "졸음", "form": "", "drug_type": "콧물"}, hits, _KwReranker("", scores=[1.0]))
    result = _c_find(ctx, "콧물약 먹으면 졸려?")
    assert ctx.retriever.efficacy_words == ["콧물"]
    assert result.drug_names == ("코감기정(예시)",)
    assert "효능에 '콧물'이(가) 적힌 일반의약품의 부작용 글" in result.appendix
    assert ctx.retriever.otc_only  # 약 종류를 물으면 일반의약품만 (2026-12-24)

    # 증상 질문은 찾을 말이 곧 효능이라 거르지 않는다
    ctx = _ctx({"kind": "symptom", "keywords": "콧물", "form": "", "drug_type": "콧물"}, hits)
    _c_find(ctx, "콧물 나는데 약")
    assert ctx.retriever.efficacy_words == []

    # 그 종류에서 맞는 약이 없으면 다른 약으로 채우지 않고 사실만
    ctx = _ctx({"kind": "side_effect", "keywords": "졸음", "form": "", "drug_type": "콧물"}, [])
    result = _c_find(ctx, "콧물약 먹으면 졸려?")
    assert result is not None and "찾지 못했음" in result.observation and not result.drug_names


def test_c_side_effect_keeps_low_but_real_matches():
    # 부작용 질문은 상대 기준을 걸지 않는다 — 머리말만 걸린 약이 1등을 차지하고 정작 '졸음'이 적힌 약이 낮게 나와서 (실측)
    hits = [_hit("가약(예시)", "이상반응 발생비율은 위약과 비슷"), _hit("나약(예시)", "졸음, 두통")]
    reranker = _KwReranker("", scores=[0.519, 0.14])
    result = _c_find(_ctx({"kind": "side_effect", "keywords": "졸음", "form": "", "drug_type": ""}, hits, reranker), "졸린 약")
    assert result.drug_names == ("가약(예시)", "나약(예시)")


def test_c_side_effect_passes_only_where_the_word_is_written():
    # 부작용 질문은 약마다 부작용 글 전체가 아니라 찾을 말이 적힌 곳만 원문으로 (2026-12-23 실측 chat-1356: 목록을 통째로 옮기다 끊김)
    long_list = ("심계항진, 빈맥, 부정맥, 얼굴창백, 저혈압을 수반한 심혈관 허탈, 경련, 진정, 졸음, 편두통, 두통, 어지러움, "
                 "불안, 긴장, 땀이 남, 허약, 불면, 환각, 무력감")
    hits = [_hit("가약(예시)", long_list), _hit("나약(예시)", "입마름, 두통, 불면, 무기력")]
    reranker = _KwReranker("", scores=[0.6, 0.5])
    result = _c_find(_ctx({"kind": "side_effect", "keywords": "졸음", "form": "", "drug_type": ""}, hits, reranker), "졸린 약")
    assert "가약(예시): 부작용에 적혀 있음" in result.observation and "졸음" in result.observation
    assert "심계항진" not in result.observation and "무력감" not in result.observation
    assert "나약(예시): 부작용 글에 '졸음' 낱말은 없음" in result.observation


def test_keyword_excerpts_cuts_around_each_word():
    from app.rules.symptoms import keyword_excerpts

    text = "가" * 50 + "졸음" + "나" * 50
    assert keyword_excerpts(text, "졸음", width=5) == ["…가가가가가졸음나나나나나…"]
    assert keyword_excerpts("두통, 구역", "졸음") == []
    assert keyword_excerpts("진정, 졸음", "졸음, 진정") == ["진정, 졸음"]


def test_side_effect_result_gets_its_own_answer_rule():
    # (2026-12-23) 부작용 글에서 찾은 결과면 증상 지시('약 이름 + 용도') 대신 그 항목 전용 지시 — 섞으면 목록을 통째로 옮겼음
    from app.prompts.base import build_prompts

    hits = [_hit("가약(예시)", "진정, 졸음, 두통")]
    side = _c_find(_ctx({"kind": "side_effect", "keywords": "졸음", "form": "", "drug_type": ""}, hits), "졸린 약")
    symptom = _c_find(_ctx({"kind": "symptom", "keywords": "졸음", "form": "", "drug_type": ""}, hits), "잠 깨는 약")
    assert side.symptom_section == "부작용" and symptom.symptom_section == ""

    prompts = build_prompts("x", "x", 400)
    side_text = prompts.answer("자료", "짧게", symptom=True, symptom_section="부작용")
    assert "부작용 (label section)" in side_text and "used for" not in side_text.split("never call")[0]
    assert prompts.answer("자료", "짧게", symptom=True) != side_text


def test_c_symptom_passes_a_card_per_drug():
    # 증상 질문은 효능 첫 문장만이 아니라 약마다 성분·효능·사용법·부작용·주의사항을 한 장으로 (2026-12-23 시험 —
    # 효능 첫 문장만 넘기면 효능이 비슷한 약이 AI에게 똑같아 보여 같은 말을 되풀이했음). 길면 줄였다고 적고, 보관법·상호작용은 뺌
    import dataclasses
    from datetime import date

    from app.schemas.drugs import DrugDetail, DrugSection

    # 주의사항은 '먹지 말 것'·'상의할 것'으로 나눠 담으므로 나눈 한 줄이 300자를 넘어야 줄임 표시가 붙는다
    long_caution = "1. 다음 사람은 복용하지 말 것 " + "가" * 350 + "\n2. 다음 사람은 상의할 것 " + "나" * 350
    detail = DrugDetail(
        id=len("두통정(예시)"), kind="human", product_name="두통정(예시)", source="식약처 e약은요",
        updated_at=date(2026, 1, 1), ingredients=["아세트아미노펜"],
        sections=[
            DrugSection(section_type="효능", body="이 약은 두통, 치통에 사용합니다.", source="식약처 e약은요"),
            DrugSection(section_type="사용법", body="15세 이상은 1회 1정 복용합니다.", source="식약처 e약은요"),
            DrugSection(section_type="주의사항", body=long_caution, source="식약처 e약은요"),
            DrugSection(section_type="상호작용", body="와파린과 함께 먹지 마세요.", source="식약처 e약은요"),
            DrugSection(section_type="보관법", body="실온 보관", source="식약처 e약은요"),
        ],
    )

    class _OneDrug:
        def get_drug(self, drug_id):
            return detail if drug_id == detail.id else None

    hits = [_hit("두통정(예시)", "이 약은 두통, 치통에 사용합니다.")]
    ctx = dataclasses.replace(_ctx({"kind": "symptom", "keywords": "두통", "form": ""}, hits), drugs=_OneDrug())
    obs = _c_find(ctx, "머리 아파").observation
    assert "[두통정(예시)]" in obs and "- 성분: 아세트아미노펜" in obs
    assert "- 사용법: 15세 이상은 1회 1정 복용합니다." in obs  # 짧으면 통째로
    assert "다음 사람은 상의할 것" in obs  # 길면 번호 항목마다 앞머리 — 뒤 항목도 남음
    assert "(뒷부분 줄임 — 전체는 근거 카드)" in obs
    assert "와파린" not in obs and "실온 보관" not in obs


def test_c_symptom_card_fills_empty_ingredients_from_label():
    # 성분이 빈 약(e약은요)은 식약처에서 성분을 받아 카드에 넣고 DB에도 저장한다 (2026-12-23 사용자 결정)
    import dataclasses
    from datetime import date

    from app.schemas.drugs import DrugDetail, DrugSection

    detail = DrugDetail(
        id=len("위장정(예시)"), kind="human", product_name="위장정(예시)", source="식약처 e약은요", item_code="200000001",
        updated_at=date(2026, 1, 1),
        sections=[DrugSection(section_type="효능", body="이 약은 속쓰림에 사용합니다.", source="식약처 e약은요")],
    )

    class _Repo:
        saved: dict = {}

        def get_drug(self, drug_id):
            return detail if drug_id == detail.id else None

        def set_ingredients(self, drug_id, names):
            self.saved[drug_id] = names

    class _Label:
        def ingredients_of(self, item_code):
            return ["파모티딘", "침강탄산칼슘"] if item_code == "200000001" else None

    repo = _Repo()
    hits = [_hit("위장정(예시)", "이 약은 속쓰림에 사용합니다.")]
    ctx = dataclasses.replace(
        _ctx({"kind": "symptom", "keywords": "속쓰림", "form": ""}, hits), drugs=repo, label=_Label()
    )
    obs = _c_find(ctx, "속이 쓰려").observation
    assert "- 성분: 파모티딘, 침강탄산칼슘" in obs
    assert repo.saved == {detail.id: ["파모티딘", "침강탄산칼슘"]}


def test_card_says_when_ingredients_are_unknown():
    # 성분을 못 찾은 약은 줄을 빼지 않고 '확인하지 못함' — 빼면 AI가 성분을 짐작해 지어낼 수 있음 (2026-12-23)
    hits = [_hit("두통정(예시)", "이 약은 두통에 사용합니다.")]
    obs = _c_find(_ctx({"kind": "symptom", "keywords": "두통", "form": ""}, hits), "머리 아파").observation
    assert "- 성분: 설명서에서 확인하지 못함" in obs


def test_old_path_also_passes_cards_with_filled_ingredients(monkeypatch):
    # DB에 약이 없어 예전 방식(e약은요 효능 검색)으로 찾아도 같은 카드로 넘기고, 빈 성분은 식약처에서 채워 저장할 설명서에도 넣는다
    import dataclasses

    from app.providers.drug_label.base import DrugLabel, LabelSection
    from app.services.chat_tools.symptom import find_drugs_by_symptom

    label = DrugLabel(
        product_name="위장정(예시)", company_name="(예시)제약", source="식약처 e약은요", url="", item_code="200000002",
        sections=[LabelSection("효능", "이 약은 속쓰림에 사용합니다."),
                  LabelSection("사용법", "15세 이상은 1회 1정 복용합니다."),
                  LabelSection("보관법", "실온 보관")],
    )

    class _Label:
        def find_by_efficacy(self, term):
            return [label] if term == "속쓰림" else []

        def ingredients_of(self, item_code):
            return ["파모티딘"]

    ctx = dataclasses.replace(
        _ctx(None, []), llm=None, label=_Label(), search_text="속쓰림", question="속쓰림 약", last_question="속쓰림 약"
    )
    result = find_drugs_by_symptom(ctx)
    assert "[위장정(예시)]" in result.observation and "- 성분: 파모티딘" in result.observation
    assert "- 사용법: 15세 이상은 1회 1정 복용합니다." in result.observation and "실온 보관" not in result.observation
    assert ctx.found_labels[0].ingredients == ("파모티딘",)


def test_late_ingredient_lookup_is_saved_after_the_answer(monkeypatch):
    # 시간 안에 못 받은 성분은 카드에 '확인하지 못함'으로 쓰고, 조회가 끝나면 DB에 저장한다 (2026-12-23 실측: 허가정보 10초·49초)
    import dataclasses
    import threading
    import time
    from datetime import date

    from app.schemas.drugs import DrugDetail, DrugSection
    from app.services.chat_tools import symptom

    monkeypatch.setattr(symptom, "CARD_INGREDIENT_WAIT", 0.05)
    detail = DrugDetail(
        id=len("위장정(예시)"), kind="human", product_name="위장정(예시)", source="식약처 e약은요", item_code="200000003",
        updated_at=date(2026, 1, 1),
        sections=[DrugSection(section_type="효능", body="이 약은 속쓰림에 사용합니다.", source="식약처 e약은요")],
    )

    class _Repo:
        def get_drug(self, drug_id):
            return detail if drug_id == detail.id else None

    class _SlowLabel:
        def ingredients_of(self, item_code):
            time.sleep(0.3)
            return ["니자티딘"]

    saved: dict = {}
    done = threading.Event()

    def save(code, names):
        saved[code] = names
        done.set()

    hits = [_hit("위장정(예시)", "이 약은 속쓰림에 사용합니다.")]
    ctx = dataclasses.replace(
        _ctx({"kind": "symptom", "keywords": "속쓰림", "form": ""}, hits),
        drugs=_Repo(), label=_SlowLabel(), save_ingredients=save,
    )
    obs = _c_find(ctx, "속이 쓰려").observation
    assert "- 성분: 설명서에서 확인하지 못함" in obs
    assert done.wait(2) and saved == {"200000003": ["니자티딘"]}


def test_cards_are_one_per_drug_even_with_the_same_use():
    # 효능이 같은 약도 묶지 않고 약마다 카드 한 장 (2026-12-24 — 묶은 줄에서 약마다 다른 '상의'·'금지'를 섞어 말했음)
    from app.services.chat_tools.symptom import _CardDrug, _cards

    def drug(name, ingredients, efficacy, caution):
        sections = {"효능": efficacy, "주의사항": caution}
        return _CardDrug(name, ingredients, lambda s, sections=sections: sections.get(s, ""))

    cards = _cards([
        drug("가약(예시)", ["가성분"], "이 약은 설사에 사용합니다.", "임부는 이 약을 복용하지 마십시오."),
        drug("나약(예시)", ["나성분"], "이 약은 설사에 사용합니다.", "임부는 복용하기 전에 의사와 상의하십시오."),
    ])
    assert [c[0] for c in cards] == ["[가약(예시)]", "[나약(예시)]"]
    assert "- 주의사항(먹으면 안 되는 사람): 임부는 이 약을 복용하지 마십시오." in cards[0]
    assert "- 주의사항(먹기 전에 상의할 사람): 임부는 복용하기 전에 의사와 상의하십시오." in cards[1]


def test_c_symptom_passes_only_top_three_cards():
    # 증상 질문은 리랭커 위 3개만 카드로 (2026-12-24, 사용자 결정)
    hits = [_hit("위" * (i + 1) + "정(예시)", "이 약은 속쓰림에 사용합니다.") for i in range(5)]  # 이름 길이가 약 번호
    result = _c_find(_ctx({"kind": "symptom", "keywords": "속쓰림", "form": ""}, hits), "속이 쓰려")
    assert result is not None and len(result.drug_names) == 3


def test_symptom_answer_gets_a_short_reminder_at_the_end():
    # 증상(효능) 답에만 도구 결과 뒤 맨 끝에 짧은 다시 말하기 (2026-12-24), 부작용 질문 답에는 붙이지 않음
    from app.prompts.base import build_prompts

    prompts = build_prompts("test", "테스트", 400)
    text = prompts.answer("자료", "짧게", symptom=True)
    assert text.endswith(prompts.symptom_tail) and "[Keep it short]" in text
    assert "[Keep it short]" not in prompts.answer("자료", "짧게", symptom=True, symptom_section="부작용")
    assert "[Keep it short]" not in prompts.answer("자료", "짧게")


class _JsonLLM:
    """chat_json_think에 정해진 답을 차례로 돌려준다. 받은 지시(system)를 남긴다."""

    def __init__(self, answers):
        self.answers, self.systems = list(answers), []

    def chat_json_think(self, system, turns, schema, think_budget, max_tokens=None):
        self.systems.append(system)
        return self.answers.pop(0)


def _run(gen):
    events = []
    while True:
        try:
            events.append(next(gen))
        except StopIteration as stop:
            return events, stop.value


def test_symptom_answer_is_written_one_drug_at_a_time():
    # 약마다 그 약 카드만 주고 따로 쓴 뒤 코드가 순서대로 붙인다 (2026-12-24 — 한 번에 주면 옆 약 내용을 섞었음, chat-0928)
    from app.prompts.base import build_prompts
    from app.services.chat.symptom_answer import CAUTION_TITLE, symptom_card_reply

    llm = _JsonLLM([
        {"opening": "배가 아프시군요.", "closing": "배를 따뜻하게 해 보세요."},
        {"fits": True, "line": "- **가약(예시)** — 복통에 쓰는 약이에요.", "caution": "임부는 먹으면 안 돼요."},
        {"fits": False, "line": "졸음에 쓰는 약이에요.", "caution": "운전 주의."},
        {"fits": True, "line": "설사에 쓰는 약이에요.", "caution": "고령자는 먼저 상의하세요."},
    ])
    cards = [("가약(예시)", "- 효능: 복통 카드"), ("나약(예시)", "- 효능: 졸음 카드"), ("다약(예시)", "- 효능: 설사 카드")]
    events, text = _run(symptom_card_reply(llm, build_prompts("test", "테스트", 400), "배가 아파", [], cards))
    # 약마다 호출에는 그 약 카드만 들어간다
    assert "복통 카드" in llm.systems[1] and "졸음 카드" not in llm.systems[1] and "설사 카드" not in llm.systems[1]
    assert "카드" not in llm.systems[0]  # 첫머리·끝맺음에는 약 카드를 주지 않음
    assert text == ("배가 아프시군요.\n\n- **가약(예시)** — 복통에 쓰는 약이에요.\n- **다약(예시)** — 설사에 쓰는 약이에요.\n\n"
                    f"{CAUTION_TITLE}\n- **가약(예시)** — 임부는 먹으면 안 돼요.\n- **다약(예시)** — 고령자는 먼저 상의하세요.\n\n"
                    "배를 따뜻하게 해 보세요.")
    assert "".join(e.text for e in events if e.type == "delta") == text  # 화면에 보낸 글 = 최종 답
    assert "나약(예시)" not in text  # AI가 맞지 않는다고 본 약은 뺌


def test_symptom_answer_drops_ungrounded_numbers_per_drug():
    from app.prompts.base import build_prompts
    from app.services.chat.symptom_answer import symptom_card_reply

    llm = _JsonLLM([
        {"opening": "속이 쓰리시군요.", "closing": "기름진 음식은 피해 보세요."},
        {"fits": True, "line": "속쓰림에 써요. 하루 5번 드세요.", "caution": "만 7세 이하는 먹으면 안 돼요."},
    ])
    _, text = _run(symptom_card_reply(
        llm, build_prompts("test", "테스트", 400), "속이 쓰려", [], [("가약(예시)", "- 주의사항: 만 7세 이하 금지")]
    ))
    assert "하루 5번" not in text and "만 7세 이하는 먹으면 안 돼요." in text  # 카드에 있는 숫자는 그대로


def test_symptom_answer_falls_back_when_intro_fails():
    from app.prompts.base import build_prompts
    from app.services.chat.symptom_answer import symptom_card_reply

    _, text = _run(symptom_card_reply(_JsonLLM([None]), build_prompts("test", "테스트", 400), "배가 아파", [], [("가약", "x")]))
    assert text is None  # 예전처럼 한 번에 쓰기로


def test_c_side_effects_of_a_drug_type_in_general_pass_cards():
    # '감기약 부작용이 뭐야' — 특정 부작용 없이 약 종류의 부작용을 통째로 물음 (2026-12-24 — AI가 '졸음'을 지어내 졸음만 찾았음)
    hits = [_hit("감기정(예시)", "감기의 여러 증상 완화"), _hit("코감기정(예시)", "감기로 인한 콧물")]
    reranker = _KwReranker("", scores=[0.9, 0.8])
    ctx = _ctx({"kind": "side_effect", "keywords": "", "form": "", "drug_type": "감기"}, hits, reranker)
    result = _c_find(ctx, "감기약 부작용이 뭐야")
    assert ctx.retriever.section == "효능" and ctx.retriever.otc_only and ctx.retriever.efficacy_words == ["감기"]
    assert reranker.queries == ["감기에 쓰는 약"]
    assert result.drug_names == ("감기정(예시)", "코감기정(예시)")
    assert result.symptom_section == "" and len(result.symptom_cards) == 2  # 증상 질문처럼 약마다 카드로 답한다
    assert result.symptom_focus == "side_effect:감기"

    # 약 종류가 없으면 예전처럼 찾을 말이 있어야 한다
    ctx = _ctx({"kind": "side_effect", "keywords": "", "form": "", "drug_type": ""}, hits)
    assert _c_find(ctx, "부작용이 뭐야") is None


def test_drug_type_question_does_not_fall_into_the_old_symptom_search():
    # 약 종류 질문인데 C가 못 찾으면 e약은요 효능 검색(증상 질문용)으로 가지 않고 사실만
    from app.services.chat_tools.symptom import find_drugs_by_symptom

    ctx = _ctx({"kind": "caution", "keywords": "임부", "form": "", "drug_type": "감기"}, [], _FailReranker())
    result = find_drugs_by_symptom(ctx)
    assert "찾지 못했음" in result.observation and not result.drug_names


def test_symptom_answer_for_a_drug_type_gets_the_side_effect_note():
    from app.prompts.base import build_prompts
    from app.services.chat.symptom_answer import symptom_card_reply

    llm = _JsonLLM([
        {"opening": "감기약 부작용이 궁금하시군요.", "closing": "드시는 제품은 약사에게 확인해 보세요."},
        {"fits": True, "line": "감기 증상이 있을 때 먹는 약이에요.", "caution": "졸릴 수 있어요."},
    ])
    prompts = build_prompts("test", "테스트", 400)
    _run(symptom_card_reply(llm, prompts, "감기약 부작용이 뭐야", [], [("가약(예시)", "- 부작용: 졸음")], "side_effect:감기"))
    assert all("medicines for 감기" in system for system in llm.systems)
    assert llm.systems[1].index("[This question]") < llm.systems[1].index("[Label card]")  # 지시는 카드 앞에

    llm = _JsonLLM([{"opening": "a", "closing": "b"}, {"fits": True, "line": "c", "caution": "d"}])
    _run(symptom_card_reply(llm, prompts, "배가 아파", [], [("가약(예시)", "x")]))
    assert not any("[This question]" in system for system in llm.systems)  # 증상 질문에는 붙이지 않음


def test_symptom_answer_asks_again_when_the_line_mentions_pregnancy():
    # '…임신·수유 중일 때 복용하는 약이에요'는 임부에게 권하는 말 (chat-1226 아로나민씨플러스정) — 한 번 다시 묻고, 그래도면 뺀다
    from app.prompts.base import build_prompts
    from app.services.chat.symptom_answer import symptom_card_reply

    llm = _JsonLLM([
        {"opening": "피곤하시군요.", "closing": "푹 쉬어 보세요."},
        {"fits": True, "line": "피로하거나 임신·수유 중일 때 먹는 약이에요.", "caution": "a"},
        {"fits": True, "line": "육체 피로가 있을 때 먹는 약이에요.", "caution": "임신 중이면 먼저 상의하세요."},
        {"fits": True, "line": "임부가 먹는 약이에요.", "caution": "b"},
        {"fits": True, "line": "수유 중일 때 먹는 약이에요.", "caution": "c"},
    ])
    cards = [("가약(예시)", "- 효능: 피로"), ("나약(예시)", "- 효능: 피로")]
    _, text = _run(symptom_card_reply(llm, build_prompts("test", "테스트", 400), "피곤해", [], cards))
    assert "[Again]" in llm.systems[2]
    assert "- **가약(예시)** — 육체 피로가 있을 때 먹는 약이에요." in text
    assert "임신 중이면 먼저 상의하세요." in text  # 주의 줄의 임신은 그대로
    assert "나약(예시)" not in text  # 다시 물어도 목록 줄에 임신·수유 → 뺌


def test_drug_type_question_keeps_only_drugs_whose_efficacy_fits_the_type():
    # '감기약 먹고 운전해도 돼?' — 효능에 '감기로 인한 발열'만 적힌 진통제는 1등의 30% 밑이면 뺀다 (2026-12-24 시험)
    from types import SimpleNamespace

    from app.services.chat_tools import symptom

    efficacy = {"종합감기정(예시)": "감기의 여러 증상(콧물, 코막힘, 재채기) 완화",
                "진통시럽(예시)": "감기로 인한 발열 및 동통, 두통, 치통"}

    class Drugs:
        def get_drug(self, drug_id):
            name = next(n for n in efficacy if len(n) == drug_id)
            return SimpleNamespace(sections=[SimpleNamespace(section_type="효능", body=efficacy[name])])

    class Reranker:
        def __init__(self):
            self.queries = []

        def rerank(self, query, docs):
            self.queries.append(query)
            if query == "감기에 쓰는 약":
                return [0.9 if "여러 증상" in d else 0.2 for d in docs]  # 0.2 < 0.9 × 0.3
            return [0.8 for _ in docs]

    hits = [_hit("종합감기정(예시)", "졸음"), _hit("진통시럽(예시)", "졸음")]
    reranker = Reranker()
    ctx = _ctx({"kind": "side_effect", "keywords": "졸음", "form": "", "drug_type": "감기"}, hits, reranker)
    from dataclasses import replace

    ctx = replace(ctx, drugs=Drugs())
    result = symptom._c_find(ctx, "감기약 먹고 운전해도 돼?")
    assert reranker.queries == ["감기에 쓰는 약", "졸음"]
    assert result.drug_names == ("종합감기정(예시)",)


def test_drug_type_caution_question_passes_cards_without_keywords():
    # '임신 중인데 진통제 먹어도 돼?' — 질문 정리가 사람 칸을 비우거나 뒤바꿔도 그 종류 약을 카드로 넘긴다 (2026-12-24)
    hits = [_hit("진통정(예시)", "통증에 사용")]
    reranker = _KwReranker("", scores=[0.9])
    ctx = _ctx({"kind": "caution", "keywords": "", "form": "", "drug_type": "진통제"}, hits, reranker)
    result = _c_find(ctx, "임신 중인데 진통제 먹어도 돼?")
    assert ctx.retriever.section == "효능" and ctx.retriever.efficacy_words == ["진통"]  # 끝의 '제'는 뗌
    assert reranker.queries == ["진통에 쓰는 약"]
    assert len(result.symptom_cards) == 1 and result.symptom_focus == "caution:진통"


def test_symptom_answer_for_a_drug_type_caution_gets_its_own_note():
    from app.prompts.base import build_prompts
    from app.services.chat.symptom_answer import symptom_card_reply

    llm = _JsonLLM([{"opening": "a", "closing": "b"}, {"fits": True, "line": "c", "caution": "d"}])
    _run(symptom_card_reply(llm, build_prompts("test", "테스트", 400), "임신 중인데 진통제", [], [("가약(예시)", "x")],
                            "caution:진통"))
    assert all("their own situation" in system for system in llm.systems)


def test_my_drugs_question_searches_only_my_drug_labels():
    # (2026-12-24) 이번 질문에 '내 약·내 기록'을 봤으면 증상 도구는 DB 전체가 아니라 내 약 설명서에서만 찾는다
    # (실측 chat-1611: '내가 지금 먹는 약 중에 졸리게 하는 거 있어?'에 내 약이 아닌 알레르기약이 근거로 붙음)
    from types import SimpleNamespace

    from app.services.chat_tools.symptom import find_drugs_by_symptom

    sec = lambda kind, body: SimpleNamespace(section_type=kind, body=body)  # noqa: E731
    labels = {
        1: SimpleNamespace(sections=[sec("부작용", "졸음, 어지러움이 나타날 수 있다."), sec("효능", "불면증")]),
        2: SimpleNamespace(sections=[sec("부작용", "구역, 설사"), sec("주의사항", "과민증 환자는 복용하지 말 것")]),
    }

    class Drugs:
        def get_drug(self, drug_id):
            return labels.get(drug_id)

    retriever = _Retriever([_hit("다른약정(예시)", "졸음")])
    from dataclasses import replace

    ctx = replace(_ctx({"kind": "side_effect", "keywords": "졸음", "form": "", "drug_type": ""}, []), retriever=retriever, drugs=Drugs())
    ctx.my_drugs["items"] = [("수면정(예시)", 1), ("위장정(예시)", 2), ("가져온약(예시)", None)]
    result = find_drugs_by_symptom(ctx)
    assert "수면정(예시): 적혀 있음" in result.observation and "졸음" in result.observation
    assert "위장정(예시): 부작용·주의사항에 '졸음' 낱말은 없음" in result.observation
    assert "확인하지 못한 약: 가져온약(예시)" in result.observation
    assert "다른약정(예시)" not in result.observation
    assert not hasattr(retriever, "section")  # 우리 약 데이터 전체 검색은 하지 않음


def test_my_drugs_list_is_shared_across_step_copies():
    # 단계마다 ctx를 replace로 복사해도 내 약 도구가 남긴 목록이 증상 도구까지 이어진다
    from dataclasses import replace

    ctx = _ctx({"kind": "side_effect", "keywords": "졸음", "form": ""}, [])
    replace(ctx, search_text="내 약").my_drugs["items"] = [("수면정(예시)", 1)]
    assert replace(ctx, search_text="졸음").my_drugs["items"] == [("수면정(예시)", 1)]


def test_mentions_person():
    # (2026-12-31) 증상 답 뒤에 누가 먹을지만 말한 질문 — 사람만 (병은 넣지 않음, 사용자 결정)
    from app.rules.symptoms import mentions_person

    for text in ("내가 먹을껀 아니고 7살짜리 얘가 먹을껀데", "우리 5살 아들이 먹을 거야", "임신 8주차인데 괜찮을까?",
                 "70대 엄마가 드실 거예요", "일곱 살 아이", "모유 수유 중이에요"):
        assert mentions_person(text), text
    for text in ("그중에 위에 부담 덜한 건?", "제일 빨리 듣는 거는?", "애매하네", "하루 세 번 먹어도 돼?", "당뇨 환자가 먹을 건데"):
        assert not mentions_person(text), text


def test_find_for_person_searches_previous_symptom_widely():
    # 앞 증상 답의 '고른 기준' 줄에서 증상 낱말을 읽어 질문 정리 없이 다시 찾고, 1등과 점수 차이로 거르지 않는다
    from app.services.chat_tools.symptom import C_PERSON_PICK, find_for_person

    hits = [_hit(f"속쓰림{i}정(예시)", "속쓰림에 사용") for i in range(8)]
    reranker = _KwReranker("", scores=[0.9, 0.8, 0.7, 0.3, 0.2, 0.1, 0.05, 0.001])
    ctx = _ctx(None, hits, reranker)  # 질문 정리를 부르면 None(실패) — 부르지 않아야 함
    previous = "…\n\n**고른 기준** AI가 질문을 '속쓰림'(으)로 정리하고, 우리 약 데이터에서 효능 글 중 …"
    result = find_for_person(ctx, previous)
    assert reranker.queries == ["속쓰림에 쓰는 약"] and ctx.retriever.otc_only
    assert len(result.drug_names) == C_PERSON_PICK and len(result.symptom_cards) == C_PERSON_PICK
    assert result.symptom_focus == "person:속쓰림"
    assert find_for_person(ctx, "증상 답이 아닌 앞 답") is None  # 고른 기준 줄이 없으면 앞 답 약 비교로


def test_person_answer_groups_drugs_by_what_the_card_says():
    from app.prompts.base import build_prompts
    from app.services.chat.symptom_answer import NO_PERSON_FIT, NOT_STATED_NOTE, PERSON_TITLES, symptom_card_reply

    cards = [("가약(예시)", "- 사용법: 15세 이상 1회 2정\n- 먹으면 안 되는 사람: 만 7세 이하의 어린이"),
             ("나약(예시)", "- 사용법: 8~14세는 1회 1/2포"),
             ("다약(예시)", "- 사용법: 성인 1회 1정")]
    llm = _JsonLLM([
        {"opening": "7살 아이가 먹을 수 있는지 봤어요.", "closing": "소아과에서 확인해 보세요."},
        {"fits": True, "line": "속쓰림에 먹는 약이에요.", "person": "must_not", "quote": "만 7세 이하의 어린이",
         "caution": "만 7세 이하는 먹으면 안 돼요."},
        # 카드에 없는 문장을 근거로 'can'이라 하면 믿지 않는다
        {"fits": True, "line": "속쓰림에 먹는 약이에요.", "person": "can", "quote": "7세는 1회 1포",
         "caution": "7살도 먹을 수 있어요."},
        {"fits": True, "line": "속쓰림에 먹는 약이에요.", "person": "not_stated", "quote": "", "caution": "아이 이야기는 없어요."},
    ])
    _, text = _run(symptom_card_reply(
        llm, build_prompts("test", "테스트", 400), "7살 아이가 먹을 건데", [], cards, "person:속쓰림"
    ))
    assert NO_PERSON_FIT in text  # 먹을 수 있다고 적힌 약이 없음
    assert PERSON_TITLES["must_not"] in text and "- **가약(예시)** — 만 7세 이하는 먹으면 안 돼요." in text
    assert PERSON_TITLES["can"] not in text
    assert text.count("- **") == 3 and NOT_STATED_NOTE in text
    assert text.index(PERSON_TITLES["must_not"]) < text.index(PERSON_TITLES["not_stated"])
    assert text.endswith("소아과에서 확인해 보세요.")
    assert "[This question]" in llm.systems[1]  # 약마다 지시에 누가 먹을지 한 줄이 붙음


def test_person_answer_lists_drugs_the_person_can_take_first():
    from app.prompts.base import build_prompts
    from app.services.chat.symptom_answer import NO_PERSON_FIT, PERSON_TITLES, symptom_card_reply

    llm = _JsonLLM([
        {"opening": "10살 아이가 먹을 수 있는지 봤어요.", "closing": "약사에게 확인해 보세요."},
        {"fits": True, "line": "속쓰림에 먹는 약이에요.", "person": "can", "quote": "8~14세는 1회 1/2포",
         "caution": "8~14세 용법이 적혀 있어요."},
    ])
    _, text = _run(symptom_card_reply(
        llm, build_prompts("test", "테스트", 400), "10살 아이가 먹을 건데", [],
        [("나약(예시)", "- 사용법: 만 15세 이상 1회 1포, 8~14세는 1회 1/2포")], "person:속쓰림",
    ))
    assert NO_PERSON_FIT not in text
    assert f"{PERSON_TITLES['can']}\n- **나약(예시)** — 속쓰림에 먹는 약이에요. 8~14세 용법이 적혀 있어요." in text
