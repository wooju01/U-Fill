"""1단계 안전 조각: 응급 사전 필터가 모델 판단보다 우선한다."""

from app.services.chat.flow import _EMERGENCY_PRE, _judge_about_drugs


class _Prompts:
    judge = "앞:{history} 질:{question}"


def test_judge_prefilter_beats_model():
    class _Exploding:
        def chat_json(self, *a, **k):
            raise AssertionError("judge를 부르면 안 된다")

    verdict, route = _judge_about_drugs(_Exploding(), _Prompts(), "진통제를 한 움큼 먹었어요")
    assert (verdict, route) == ("emergency", None)
    assert _EMERGENCY_PRE.search("진통제를 한 움큼 먹었어요")
