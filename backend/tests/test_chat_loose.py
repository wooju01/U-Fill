"""(실험 브랜치 experiment/loosen-code-rules) 채팅 규칙을 푼 상태 — AI가 판단하고 코드는 돕는다.

다른 테스트는 conftest가 스위치(chat_tools/base.LOOSE_RULES)를 꺼서 예전 규칙을 확인하고, 여기서만 켠다.
"""

import pytest

from tests.test_chat import _ask, _PlanningLLM, _use_llm


@pytest.fixture(autouse=True)
def _loose(monkeypatch, client, auth_headers):
    from app.services.chat_tools import base as switch

    monkeypatch.setattr(switch, "LOOSE_RULES", True)
    client.headers.update(auth_headers)


def test_loose_follows_ai_answer_without_forcing_search(client):
    # AI가 찾지 않고 답하겠다고 하면 규칙이 약 검색으로 되돌리지 않는다
    llm = _PlanningLLM("answer")
    _use_llm(llm)
    body = _ask(client, "항응고정 먹을 때 조심할 거 있어?")
    assert body["tools_used"] == []


def test_loose_keeps_safety_check_but_adds_no_fixed_note(client):
    # 단정 문장 빼기(③)는 남기고, ※ 고정 안내는 붙이지 않는다
    class SureLLM(_PlanningLLM):
        def chat(self, system, turns):
            self.systems.append(system)
            return "항응고정은 출혈에 주의해야 해요. 같이 먹어도 괜찮아요."

    _use_llm(SureLLM(("search_our_drugs", "항응고정")))
    body = _ask(client, "항응고정 먹을 때 조심할 거 있어?")
    assert "출혈" in body["reply"] and "괜찮아요" not in body["reply"]
    assert "※" not in body["reply"]


def test_loose_does_not_use_overview_cells(client):
    # 약을 통째로 물어도 코드가 칸을 맞춘 항목별 정리 대신 AI가 글로 답한다
    llm = _PlanningLLM(("search_our_drugs", "항응고정"))
    _use_llm(llm)
    body = _ask(client, "항응고정 뭐야?")
    assert "정리했어요" not in body["reply"] and "확인해 드릴게요." in body["reply"]
