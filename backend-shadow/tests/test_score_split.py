"""구성 A(호출 분리) 하네스 단위 테스트: verdict 전용 프롬프트·추출 스키마·합산 route."""

import importlib.util
from pathlib import Path

import pytest

_SCORE_PATH = Path(__file__).resolve().parents[1] / "scripts" / "score.py"


@pytest.fixture(scope="module")
def score():
    spec = importlib.util.spec_from_file_location("shadow_score", _SCORE_PATH)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _prompts():
    from app.prompts.base import build_prompts
    return build_prompts("test", "t", 400)


def test_verdict_only_prompt_drops_extraction(score):
    s = score._verdict_only_system(_prompts())
    assert '"my_drugs"' not in s
    assert "drugs, my_drugs" not in s
    assert '"route"' not in s
    assert "check_interactions" not in s
    # 분류 규칙과 thought·verdict 키 순서는 남는다
    assert "thought, verdict." in s
    assert '"general"' in s and "medication-habit" in s


def test_verdict_only_prompt_fails_on_changed_judge(score):
    import dataclasses

    changed = dataclasses.replace(_prompts(), judge="전혀 다른 프롬프트")
    with pytest.raises(AssertionError):
        score._verdict_only_system(changed)


def test_verdict_only_schema_has_no_route(score):
    assert set(score._VERDICT_ONLY_SCHEMA["properties"]) == {"thought", "verdict"}
    assert score._VERDICT_ONLY_SCHEMA["required"] == ["thought", "verdict"]


def test_extract_split_schema(score):
    assert set(score._EXTRACT_SPLIT_SCHEMA["properties"]) == {"drugs", "my_drugs"}


def test_split_route_needs_drugs_verdict(score):
    # verdict가 drugs가 아니면 추출이 있어도 route 없음
    assert score._split_route("general", ["타이레놀"], False) is None
    assert score._split_route(None, ["와파린", "아스피린"], False) is None
    assert score._split_route("drugs", ["와파린", "아스피린"], False) == "check_interactions"
    assert score._split_route("drugs", ["타이레놀"], True) == "check_interactions"
    assert score._split_route("drugs", ["타이레놀"], False) is None
    assert score._split_route("drugs", [], False) is None
