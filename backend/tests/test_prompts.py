"""채팅 프롬프트 = 공통(common.py) + 모델별 세부(<모델>.py)."""

import pytest

from app.prompts import PROMPTS
from app.prompts.base import build_prompts
from app.prompts.common import COMMON


def test_detail_prompt_overrides_only_what_it_sets():
    detail = build_prompts("new-model", "새 모델", 800, answer_head="새 모델용 답변 지시\n")
    assert detail.answer_head == "새 모델용 답변 지시\n"
    assert detail.plan == COMMON["plan"] and detail.overview == COMMON["overview"]
    assert detail.plan_observation_limit == 800 and detail.label == "새 모델"
    # 작은 모델용 끝 지시는 공통에 없다 — 필요한 모델만 세부에 둔다
    assert detail.answer_tail == ""


def test_unknown_field_name_is_an_error():
    # 칸 이름 오타로 공통 문장이 그대로 쓰이지 않게
    with pytest.raises(ValueError, match="answer_haed"):
        build_prompts("new-model", "새 모델", 800, answer_haed="…")


def test_registered_models_have_labels():
    # 나중에 사용자가 시험을 마친 모델 중에서 고를 때 화면에 보일 이름
    assert PROMPTS["medgemma"].label == "MedGemma 4B"
    assert all(p.label for p in PROMPTS.values())
    # MedGemma 4B는 끝 지시를 쓴다 (작은 모델은 끝의 지시를 더 잘 따름)
    assert "[답하기 전에]" in PROMPTS["medgemma"].answer_tail
