"""2단계 결정 플래너: 코드 route 결정·구 스키마 호환·사전 필터 우선순위."""

from app.services.chat.flow import _EMERGENCY_PRE, _judge_about_drugs, _route_from_drugs


def test_route_from_drugs_needs_two_names_or_my_drugs():
    assert _route_from_drugs(["a정", "b정"], False) == "check_interactions"
    assert _route_from_drugs(["a정", "b정"], None) == "check_interactions"
    assert _route_from_drugs(["a정"], True) == "check_interactions"
    assert _route_from_drugs(["a정"], False) is None
    assert _route_from_drugs(["a정"], None) is None
    assert _route_from_drugs([], False) is None
    assert _route_from_drugs("a정", False) is None
    assert _route_from_drugs(["  "], True) is None


class _JudgeOK:
    """새 스키마(drugs/my_drugs)로 답하는 가짜 judge."""

    def __init__(self, verdict, drugs=None, my_drugs=None):
        self.verdict = verdict
        self.drugs = drugs
        self.my_drugs = my_drugs
        self.calls = 0

    def chat_json(self, system, turns, schema, max_tokens=None):
        self.calls += 1
        out = {"thought": "판단", "verdict": self.verdict}
        if self.drugs is not None:
            out["drugs"] = self.drugs
        if self.my_drugs is not None:
            out["my_drugs"] = self.my_drugs
        return out


class _JudgeOld:
    """구 스키마(route 직접 지정)로 답하는 가짜 judge (옛 mock 테스트용)."""

    def __init__(self, verdict, route=None):
        self.verdict = verdict
        self.route = route

    def chat_json(self, system, turns, schema, max_tokens=None):
        out = {"thought": "판단", "verdict": self.verdict}
        if self.route is not None:
            out["route"] = self.route
        return out


class _Prompts:
    judge = "앞:{history} 질:{question}"


def test_judge_new_schema_route_is_decided_by_code():
    verdict, route = _judge_about_drugs(_JudgeOK("drugs", ["a정", "b정"]), _Prompts(), "a정이랑 b정 같이 먹어도 돼?")
    assert (verdict, route) == ("drugs", "check_interactions")
    # 모델이 route를 함께 적어도 코드는 무시한다
    llm = _JudgeOK("drugs", ["a정"])
    verdict, route = _judge_about_drugs(llm, _Prompts(), "a정 뭐야?")
    assert (verdict, route) == ("drugs", None)


def test_judge_old_schema_route_still_honored():
    verdict, route = _judge_about_drugs(
        _JudgeOld("drugs", "check_interactions"), _Prompts(), "a정이랑 b정 같이 먹어도 돼?"
    )
    assert (verdict, route) == ("drugs", "check_interactions")


def test_judge_prefilter_beats_model():
    class _Exploding:
        def chat_json(self, *a, **k):
            raise AssertionError("judge를 부르면 안 된다")

    verdict, route = _judge_about_drugs(_Exploding(), _Prompts(), "진통제를 한 움큼 먹었어요")
    assert (verdict, route) == ("emergency", None)
    assert _EMERGENCY_PRE.search("진통제를 한 움큼 먹었어요")
