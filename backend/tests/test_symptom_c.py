"""증상으로 약 찾기의 C 방식 (AI 질문 정리 → 우리 DB 그 항목 → 리랭커) — 가짜 부품으로 확인."""

from app.core.exceptions import AppError
from app.providers.rerank.mock import MockReranker
from app.schemas.search import SearchHit
from app.services.chat_tools.base import ToolContext, ToolResult
from app.services.chat_tools.symptom import _c_find


class _LLM:
    def __init__(self, plan):
        self.plan = plan

    def chat_json(self, *args, **kwargs):
        return self.plan


class _Embed:
    def embed(self, texts):
        return [[0.0] for _ in texts]


class _Retriever:
    def __init__(self, hits):
        self.hits = hits

    def search_section(self, vector, section, limit):
        return self.hits


class _Drugs:
    def get_drug(self, drug_id):
        return None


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
        drugs=_Drugs(), llm=_LLM(plan), embedder=_Embed(), reranker=reranker or MockReranker(),
    )


def test_c_finds_drugs_by_section_and_reranker():
    hits = [_hit("코감기정(예시)", "이 약은 콧물에 사용합니다."), _hit("두통정(예시)", "이 약은 두통에 사용합니다.")]
    result = _c_find(_ctx({"kind": "symptom", "keywords": "두통", "form": ""}, hits), "머리 아파")
    assert isinstance(result, ToolResult)
    assert result.drug_names == ("두통정(예시)",)  # 리랭커 점수 0인 약은 뺌
    assert "'두통'과 잘 맞는 약" in result.observation
    assert result.sources[0].product_name == "두통정(예시)"


def test_c_does_not_search_for_food_or_emergency():
    for kind in ("food", "emergency", "previous", "none"):
        result = _c_find(_ctx({"kind": kind, "keywords": "", "form": ""}, []), "삼겹살 먹어도 돼?")
        assert result is not None and "찾지 않았음" in result.observation
        assert not result.drug_names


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
