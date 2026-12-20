"""route 코드 결정 단위 테스트: 모델은 약 이름만 뽑고, 병용 경로는 코드가 정한다."""

from app.providers.llm.base import ChatTurn, LLMProvider
from app.services.chat.flow import _judge_about_drugs, _route_from_drugs


def test_single_drug_with_food_has_no_route():
    # 약 1개 + 음식(자몽·술)은 병용 확인 경로가 아니다
    assert _route_from_drugs(["타이레놀"], False) is None


def test_two_drugs_have_route():
    # 약 2개는 병용 확인 경로다
    assert _route_from_drugs(["와파린", "아스피린"], False) == "check_interactions"


def test_my_drugs_plus_one_drug_has_route():
    # 내 약 + 약 1개는 병용 확인 경로다
    assert _route_from_drugs(["타이레놀"], True) == "check_interactions"


def test_no_drugs_has_no_route():
    # 약 0개는 병용 확인 경로가 아니다
    assert _route_from_drugs([], False) is None
    assert _route_from_drugs([], True) is None


def test_non_list_or_blank_drugs_have_no_route():
    assert _route_from_drugs("타이레놀", False) is None
    assert _route_from_drugs(["  ", None, 123], True) is None


class _ExtractionLLM(LLMProvider):
    """judge 스키마에는 정해 둔 추출값을 낸다."""

    def __init__(self, decided):
        self.decided = decided

    def chat(self, system, turns):
        return "확인해 드릴게요."

    def chat_json(self, system, turns, schema, max_tokens=None):
        return self.decided


def _prompts():
    from app.prompts.base import build_prompts
    return build_prompts("test", "t", 400)


def test_judge_maps_extraction_to_route():
    llm = _ExtractionLLM({"thought": "병용", "verdict": "drugs", "drugs": ["와파린", "아스피린"], "my_drugs": False})
    assert _judge_about_drugs(llm, _prompts(), "같이 먹어도 돼?") == ("drugs", "check_interactions", False)
    llm = _ExtractionLLM({"thought": "내 약", "verdict": "drugs", "drugs": ["타이레놀"], "my_drugs": True})
    assert _judge_about_drugs(llm, _prompts(), "같이 먹어도 돼?") == ("drugs", "check_interactions", False)
    llm = _ExtractionLLM({"thought": "음식", "verdict": "drugs", "drugs": ["타이레놀"], "my_drugs": False})
    assert _judge_about_drugs(llm, _prompts(), "술 마셔도 돼?") == ("drugs", None, False)


def test_judge_ignores_model_returned_route():
    # 모델이 route를 돌려줘도 쓰지 않는다 (모델은 추출만 한다)
    llm = _ExtractionLLM(
        {"thought": "판단", "verdict": "drugs", "route": "check_interactions", "drugs": [], "my_drugs": False}
    )
    assert _judge_about_drugs(llm, _prompts(), "안녕") == ("drugs", None, False)
