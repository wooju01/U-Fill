"""채팅 프롬프트 = 공통(common.py) + 모델별 jsonc(models.jsonc)."""

import pytest

from app.prompts import PROMPTS
from app.prompts.base import build_prompts
from app.prompts.common import COMMON
from app.prompts.loader import load_prompts, loads_jsonc, model_defaults, pack_to_prompts, preload_order, render_ini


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
    assert set(PROMPTS) == {"medgemma", "medgemma2", "lfm3"}
    assert all(p.label for p in PROMPTS.values())
    assert PROMPTS["medgemma"].label == "MedGemma 4B"
    # MedGemma 4B는 끝 지시를 쓴다 (작은 모델은 끝의 지시를 더 잘 따름)
    assert "[Before answering]" in PROMPTS["medgemma"].answer_tail
    # 임베딩(bge-m3)·OCR(surya)은 채팅 묶음에 없다
    assert "bge-m3" not in PROMPTS
    assert "surya" not in PROMPTS
    # 기본 모델과 미리 받기 순서는 models.jsonc 맨 위에서 정한다
    assert model_defaults() == ("medgemma2", "bge-m3")
    assert preload_order() == ["bge-m3", "medgemma2", "surya"]


def test_jsonc_allows_comments_and_trailing_commas():
    pack = loads_jsonc('{\n// 설명\n"a": 1,\n"b": [1, 2,],\n"문자열 // 안": "쉼표, 유지",\n}')
    assert pack == {"a": 1, "b": [1, 2], "문자열 // 안": "쉼표, 유지"}


def test_lfm3_plan_replace_tracks_common():
    # 공통 plan 문장이 바뀌면 lfm3 묶음이 읽을 때 바로 깨진다 (낡은 바꾸기가 조용히 안 먹지 않게)
    assert "인후통 발열" in PROMPTS["lfm3"].plan
    with pytest.raises(ValueError, match="바꿀 문장이 없음"):
        pack_to_prompts("lfm3", {"plan_observation_limit": 400, "overrides": {
            "plan": {"replace": {"old": "없는 문장", "new": "…"}},
        }})


def test_plan_replace_list_applies_in_order():
    # 같은 칸에 여러 곳 바꾸기 (w4: plan 2곳). 순서대로 적용되고 하나라도 없으면 오류.
    pack = pack_to_prompts("m", {"plan_observation_limit": 400, "overrides": {
        "plan": {"replace": [
            {"old": "Never repeat an action with the same query.", "new": "Never repeat."},
            {"old": "Output only the drug name token(s).", "new": "Output only names."},
        ]},
    }})
    assert "Never repeat." in pack.plan and "Output only names." in pack.plan
    with pytest.raises(ValueError, match="바꿀 문장이 없음"):
        pack_to_prompts("m", {"plan_observation_limit": 400, "overrides": {
            "plan": {"replace": [
                {"old": "Never repeat an action with the same query.", "new": "…"},
                {"old": "없는 문장", "new": "…"},
            ]},
        }})


def test_file_path_becomes_model_in_ini():
    packs = {"local": {"server": {"options": {"file-path": "~/models/가져온모델.gguf", "c": 4096}}}}
    ini = render_ini(packs)
    assert "model = " in ini and "가져온모델.gguf" in ini
    assert "file-path" not in ini and "hf-repo" not in ini


def test_hf_repo_and_file_path_together_is_an_error():
    packs = {"local": {"server": {"options": {"hf-repo": "a/b:Q4", "file-path": "/tmp/x.gguf"}}}}
    with pytest.raises(ValueError, match="하나만"):
        render_ini(packs)


def test_gpu_becomes_n_gpu_layers_in_ini():
    assert "n-gpu-layers = 999" in render_ini({"m": {"server": {"options": {"gpu": True, "c": 1}}}})
    assert "n-gpu-layers = 0" in render_ini({"m": {"server": {"options": {"gpu": False, "c": 1}}}})
    assert "n-gpu-layers = 28" in render_ini({"m": {"server": {"options": {"gpu": 28, "c": 1}}}})
    ini = render_ini({"m": {"server": {"options": {"gpu": True, "c": 1}}}})
    assert "gpu" not in ini.replace("n-gpu-layers", "")
    with pytest.raises(ValueError, match="gpu"):
        render_ini({"m": {"server": {"options": {"gpu": 0.5, "c": 1}}}})
    with pytest.raises(ValueError, match="하나만"):
        render_ini({"m": {"server": {"options": {"gpu": True, "n-gpu-layers": 5}}}})


def test_local_file_overrides_server_options(tmp_path):
    from app.prompts.loader import load_packs

    base = tmp_path / "models.jsonc"
    base.write_text('{"default_chat": "m", "default_embedding": "m", "models": '
                    '{"m": {"server": {"options": {"hf-repo": "o/m:Q", "c": 1, "gpu": true}}}}}')
    (tmp_path / "models.local.jsonc").write_text(
        '{"models": {"m": {"server": {"options": {"n-gpu-layers": 8}}}, "x": {"server": {"options": {}}}}}')
    packs = load_packs(base)
    # 조절값이 덮고 gpu 약식은 빠진다. base에 없는 이름·빈 값은 무시한다
    assert packs["m"]["server"]["options"] == {"hf-repo": "o/m:Q", "c": 1, "n-gpu-layers": 8}
    assert "x" not in packs
    # 로컬 파일이 없어도 base 그대로 읽힌다
    (tmp_path / "models.local.jsonc").unlink()
    assert load_packs(base)["m"]["server"]["options"]["gpu"] is True


def test_bad_pack_is_an_error(tmp_path):
    bad = tmp_path / "models.jsonc"
    bad.write_text('{"models": {"x": {"plan_observation_limit": 400, "overrides": {"answer_haed": "…"}}}}', encoding="utf-8")
    with pytest.raises(ValueError, match="answer_haed"):
        load_prompts(bad)
    bad.write_text('{"models": {"x": {"label": "엑스"}}}', encoding="utf-8")
    with pytest.raises(ValueError, match="plan_observation_limit"):
        load_prompts(bad)


def test_records_answer_does_not_carry_over_alcohol_topic():
    # 내 기록 목록 답에 앞 대화의 술 이야기가 옮지 않게 (실측: '리스트업 해서 자세하게'에
    # '술과 같이 먹어도 되는지는 약사에게 확인해 주세요'가 붙음)
    assert "unless the user's last question asks about them" in COMMON["record_rule"]
