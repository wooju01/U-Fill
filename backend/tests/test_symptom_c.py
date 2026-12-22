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
    for kind in ("food", "emergency", "none"):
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
