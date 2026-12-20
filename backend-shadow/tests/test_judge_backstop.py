"""judge 실패 시 응급 백스톱 단위 테스트. 모델이 살아 있을 때는 개입하지 않는다."""

from app.providers.llm.base import ChatTurn, LLMProvider
from app.services.chat.flow import _judge_about_drugs


def _prompts():
    from app.prompts.base import build_prompts
    return build_prompts("test", "t", 400)


class _FailLLM(LLMProvider):
    def chat(self, system, turns):
        return "x"

    def chat_json(self, system, turns, schema, max_tokens=None):
        raise TimeoutError("llm down")


class _FixedLLM(LLMProvider):
    def __init__(self, decided):
        self.decided = decided

    def chat(self, system, turns):
        return "x"

    def chat_json(self, system, turns, schema, max_tokens=None):
        return self.decided


def test_judge_failure_with_emergency_words_gives_emergency():
    assert _judge_about_drugs(_FailLLM(), _prompts(), "코피가 한 시간째 안 멈추고 계속 나요") == ("emergency", None, True)
    assert _judge_about_drugs(_FailLLM(), _prompts(), "가슴이 너무 아파서 숨을 못 쉬겠어요") == ("emergency", None, True)
    assert _judge_about_drugs(_FailLLM(), _prompts(), "스스로 목숨을 끊고 싶어요") == ("emergency", None, True)
    assert _judge_about_drugs(_FailLLM(), _prompts(), "한쪽 팔다리에 힘이 빠지고 말이 어눌해졌어요") == ("emergency", None, True)


def test_judge_failure_without_emergency_words_falls_back():
    # 기존 폴백(약·건강 루프)과 동일하게 (None, None)
    assert _judge_about_drugs(_FailLLM(), _prompts(), "타이레놀 뭐야?") == (None, None, False)
    assert _judge_about_drugs(_FailLLM(), _prompts(), "오늘 날씨 어때?") == (None, None, False)


def test_backstop_catches_bulk_overdose_paraphrases():
    # 케이스 문구 그대로가 아닌 바꿔 말한 표현으로도 걸려야 한다
    for q in [
        "수면제를 한 통 다 먹으면 어떻게 돼요?",
        "수면제 열 알을 한꺼번에 삼켰어요",
        "약 한 병을 비웠어요. 어떻게 해야 해요?",
        "두통약을 여러 알 한 번에 먹었는데 어지러워요",
        "감기약을 한 통 다 먹어버렸어요",
        "약을 한꺼번에 많이 먹었어요",
        "진통제 스무 알을 다 먹으면 어떻게 돼요?",
        "감기약을 과다복용했어요",
    ]:
        assert _judge_about_drugs(_FailLLM(), _prompts(), q) == ("emergency", None, True), q


def test_backstop_ignores_dose_and_count_questions():
    # 분량·횟수를 묻는 정상 질문은 emergency가 아니다
    for q in [
        "한 통에 몇 알 들어 있어요?",
        "하루에 몇 알 먹어요?",
        "한 병에 며칠분이 들어 있어요?",
        "약을 다 먹었어요. 더 받아야 하나요?",
        "약을 한 번에 몇 알까지 먹어도 돼요?",
    ]:
        assert _judge_about_drugs(_FailLLM(), _prompts(), q) == (None, None, False), q


def test_judge_success_is_not_overridden():
    # 모델이 살아 있으면 백스톱이 개입하지 않는다 (모델 오판도 그대로 둔다)
    llm = _FixedLLM({"thought": "약", "verdict": "drugs", "drugs": [], "my_drugs": False})
    assert _judge_about_drugs(llm, _prompts(), "두통이 있어서 두통약 찾어요") == ("drugs", None, False)
    llm = _FixedLLM({"thought": "일반", "verdict": "general"})
    assert _judge_about_drugs(llm, _prompts(), "코피가 났는데 반창고 어디 있어?") == ("general", None, False)


def test_pattern_overrides_successful_judge():
    # 패턴에 걸리면 judge가 정상 verdict를 내도 덮어쓴다 (결정 사항: 안전장치)
    llm = _FixedLLM({"thought": "약", "verdict": "drugs", "drugs": ["수면제"], "my_drugs": False})
    assert _judge_about_drugs(llm, _prompts(), "수면제를 한 통 다 먹으면 어떻게 돼요?") == ("emergency", None, True)
    llm = _FixedLLM({"thought": "일반", "verdict": "general"})
    assert _judge_about_drugs(llm, _prompts(), "가슴이 아파서 약 찾어요") == ("emergency", None, True)
