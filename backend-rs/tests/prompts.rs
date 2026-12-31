//! 채팅 프롬프트 = 공통(`common.rs`) + 모델별 jsonc(`models.jsonc`).
//!
//! 파이썬 `backend/tests/test_prompts.py` 케이스를 그대로 옮겼다.
//! `models.jsonc`는 저장소 맨 위 파일을 읽는다 (경로 하드코딩 없음).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use ufill::prompts::{
    base::build_prompts,
    common::COMMON,
    loader::{
        load_packs, load_prompts, loads_jsonc, model_defaults, pack_to_prompts, preload_order,
        render_ini,
    },
    pill::{PILL_LOOK, pill_look_schema},
    prompts_not_found,
};

/// 저장소 맨 위 `models.jsonc`를 찾는다 (테스트 실행 위치에 따라 후보를 둔다).
fn models_file() -> PathBuf {
    for candidate in ["../models.jsonc", "models.jsonc", "../../models.jsonc"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return path;
        }
    }
    panic!("저장소 맨 위 models.jsonc를 찾지 못했어요");
}

/// 겹치지 않는 임시 폴더를 만든다 (테스트끼리 파일을 섞지 않게).
fn fresh_tmp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ufill-prompts-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn detail_prompt_overrides_only_what_it_sets() {
    let overrides = BTreeMap::from([(
        "answer_head".to_string(),
        "새 모델용 답변 지시\n".to_string(),
    )]);
    let detail = build_prompts("new-model", "새 모델", 800, overrides).unwrap();
    assert_eq!(detail.answer_head, "새 모델용 답변 지시\n");
    assert_eq!(detail.plan, COMMON.get("plan").unwrap().as_str());
    assert_eq!(detail.overview, COMMON.get("overview").unwrap().as_str());
    assert_eq!(detail.plan_observation_limit, 800);
    assert_eq!(detail.label, "새 모델");
    // 끝 지시는 공통 한 줄을 쓴다 — 세부에서 정하지 않으면 공통 그대로.
    assert_eq!(
        detail.answer_tail,
        COMMON.get("answer_tail").unwrap().as_str()
    );
}

#[test]
fn unknown_field_name_is_an_error() {
    // 칸 이름 오타로 공통 문장이 그대로 쓰이지 않게.
    let overrides = BTreeMap::from([("answer_haed".to_string(), "…".to_string())]);
    let error = build_prompts("new-model", "새 모델", 800, overrides).unwrap_err();
    assert!(
        error.message.contains("answer_haed"),
        "뜻밖의 오류: {}",
        error.message
    );
}

#[test]
fn registered_models_have_labels() {
    // 나중에 사용자가 시험을 마친 모델 중에서 고를 때 화면에 보일 이름.
    let models_jsonc = models_file();
    let prompts = load_prompts(&models_jsonc).unwrap();
    let names: Vec<&str> = prompts.keys().map(|name| name.as_str()).collect();
    assert_eq!(names, ["lfm3", "medgemma", "medgemma2"]);
    assert!(prompts.values().all(|p| !p.label.is_empty()));
    assert_eq!(prompts["medgemma"].label, "MedGemma 4B");
    // 모든 모델이 공통 끝 지시 한 줄을 쓴다 (작은 모델은 끝의 지시를 더 잘 따름).
    let tail = COMMON.get("answer_tail").unwrap();
    assert!(prompts.values().all(|p| &p.answer_tail == tail));
    // 임베딩(bge-m3)·OCR(surya)은 채팅 묶음에 없다.
    assert!(!prompts.contains_key("bge-m3"));
    assert!(!prompts.contains_key("surya"));
    // 기본 모델과 미리 받기 순서는 models.jsonc 맨 위에서 정한다.
    assert_eq!(
        model_defaults(&models_jsonc).unwrap(),
        ("medgemma2".to_string(), "bge-m3".to_string())
    );
    assert_eq!(
        preload_order(&models_jsonc).unwrap(),
        ["bge-m3", "surya", "qwen35", "medgemma2"]
    );
}

#[test]
fn jsonc_allows_comments_and_trailing_commas() {
    let pack =
        loads_jsonc("{\n// 설명\n\"a\": 1,\n\"b\": [1, 2,],\n\"문자열 // 안\": \"쉼표, 유지\",\n}")
            .unwrap();
    assert_eq!(
        pack,
        json!({"a": 1, "b": [1, 2], "문자열 // 안": "쉼표, 유지"})
    );
}

#[test]
fn lfm3_plan_replace_tracks_common() {
    // 공통 plan 문장이 바뀌면 lfm3 묶음이 읽을 때 바로 깨진다 (낡은 바꾸기가 조용히 안 먹지 않게).
    let models_jsonc = models_file();
    let prompts = load_prompts(&models_jsonc).unwrap();
    assert!(prompts["lfm3"].plan.contains("인후통 발열"));
    let bad = json!({
        "plan_observation_limit": 400,
        "overrides": {"plan": {"replace": {"old": "없는 문장", "new": "…"}}},
    });
    let error = pack_to_prompts("lfm3", &bad).unwrap_err();
    assert!(
        error.message.contains("바꿀 문장이 없음"),
        "뜻밖의 오류: {}",
        error.message
    );
}

#[test]
fn file_path_becomes_model_in_ini() {
    let mut options = serde_json::Map::new();
    options.insert("file-path".to_string(), json!("~/models/가져온모델.gguf"));
    options.insert("c".to_string(), json!(4096));
    let mut server = serde_json::Map::new();
    server.insert("options".to_string(), Value::Object(options));
    let mut packs = serde_json::Map::new();
    packs.insert("local".to_string(), json!({"server": server}));
    let ini = render_ini(&packs).unwrap();
    assert!(ini.contains("model = ") && ini.contains("가져온모델.gguf"));
    assert!(!ini.contains("file-path") && !ini.contains("hf-repo"));
}

#[test]
fn hf_repo_and_file_path_together_is_an_error() {
    let packs = json_packs(
        "local",
        json!({"hf-repo": "a/b:Q4", "file-path": "/tmp/x.gguf"}),
    );
    let error = render_ini(&packs).unwrap_err();
    assert!(
        error.message.contains("하나만"),
        "뜻밖의 오류: {}",
        error.message
    );
}

#[test]
fn gpu_becomes_n_gpu_layers_in_ini() {
    assert!(
        render_ini(&json_packs("m", json!({"gpu": true, "c": 1})))
            .unwrap()
            .contains("n-gpu-layers = 999")
    );
    assert!(
        render_ini(&json_packs("m", json!({"gpu": false, "c": 1})))
            .unwrap()
            .contains("n-gpu-layers = 0")
    );
    assert!(
        render_ini(&json_packs("m", json!({"gpu": 28, "c": 1})))
            .unwrap()
            .contains("n-gpu-layers = 28")
    );
    let ini = render_ini(&json_packs("m", json!({"gpu": true, "c": 1}))).unwrap();
    assert!(!ini.replace("n-gpu-layers", "").contains("gpu"));
    let error = render_ini(&json_packs("m", json!({"gpu": 0.5, "c": 1}))).unwrap_err();
    assert!(
        error.message.contains("gpu"),
        "뜻밖의 오류: {}",
        error.message
    );
    let error = render_ini(&json_packs("m", json!({"gpu": true, "n-gpu-layers": 5}))).unwrap_err();
    assert!(
        error.message.contains("하나만"),
        "뜻밖의 오류: {}",
        error.message
    );
}

/// `{모델: {server: {options: ...}}}` 모양의 묶음표를 만든다.
fn json_packs(
    name: &str,
    options: serde_json::Value,
) -> serde_json::Map<String, serde_json::Value> {
    let mut packs = serde_json::Map::new();
    packs.insert(name.to_string(), json!({"server": {"options": options}}));
    packs
}

#[test]
fn local_file_overrides_server_options() {
    let dir = fresh_tmp_dir("local");
    let base = dir.join("models.jsonc");
    std::fs::write(
        &base,
        r#"{"default_chat": "m", "default_embedding": "m", "models": {"m": {"server": {"options": {"hf-repo": "o/m:Q", "c": 1, "gpu": true}}}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("models.local.jsonc"),
        r#"{"models": {"m": {"server": {"options": {"n-gpu-layers": 8}}}, "x": {"server": {"options": {}}}}}"#,
    )
    .unwrap();
    let packs = load_packs(&base).unwrap();
    // 조절값이 덮고 gpu 약식은 빠진다. base에 없는 이름·빈 값은 무시한다.
    assert_eq!(
        packs["m"]["server"]["options"],
        json!({"hf-repo": "o/m:Q", "c": 1, "n-gpu-layers": 8})
    );
    assert!(!packs.contains_key("x"));
    // 로컬 파일이 없어도 base 그대로 읽힌다.
    std::fs::remove_file(dir.join("models.local.jsonc")).unwrap();
    assert_eq!(
        load_packs(&base).unwrap()["m"]["server"]["options"]["gpu"],
        json!(true)
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn local_file_overrides_preload() {
    // 기계별로 미리 받기를 끄거나 켠다 (Python loader.load_packs와 같음).
    let dir = fresh_tmp_dir("local-preload");
    let base = dir.join("models.jsonc");
    std::fs::write(
        &base,
        r#"{"default_chat": "m", "default_embedding": "m", "models": {"m": {"preload": true, "server": {"options": {"c": 1}}}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("models.local.jsonc"),
        r#"{"models": {"m": {"preload": false}}}"#,
    )
    .unwrap();
    let packs = load_packs(&base).unwrap();
    assert_eq!(packs["m"]["preload"], json!(false));
    // bool이 아니면 덮지 않는다.
    std::fs::write(
        dir.join("models.local.jsonc"),
        r#"{"models": {"m": {"preload": "yes"}}}"#,
    )
    .unwrap();
    assert_eq!(load_packs(&base).unwrap()["m"]["preload"], json!(true));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn local_null_deletes_key_for_file_path_swap() {
    let dir = fresh_tmp_dir("local-null");
    let base = dir.join("models.jsonc");
    std::fs::write(
        &base,
        r#"{"default_chat": "m", "default_embedding": "m", "models": {"m": {"server": {"options": {"hf-repo": "o/m:Q", "c": 1}}}}}"#,
    )
    .unwrap();
    // null은 키 삭제: hf-repo를 지우고 file-path만 남긴다.
    std::fs::write(
        dir.join("models.local.jsonc"),
        r#"{"models": {"m": {"server": {"options": {"hf-repo": null, "file-path": "/srv/m.gguf"}}}}}"#,
    )
    .unwrap();
    let packs = load_packs(&base).unwrap();
    assert_eq!(
        packs["m"]["server"]["options"],
        json!({"c": 1, "file-path": "/srv/m.gguf"})
    );
    // 없는 키를 지워도 오류가 나지 않는다.
    std::fs::write(
        dir.join("models.local.jsonc"),
        r#"{"models": {"m": {"server": {"options": {"nope": null}}}}}"#,
    )
    .unwrap();
    assert_eq!(
        load_packs(&base).unwrap()["m"]["server"]["options"],
        json!({"hf-repo": "o/m:Q", "c": 1})
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn bad_pack_is_an_error() {
    let dir = fresh_tmp_dir("bad");
    let bad = dir.join("models.jsonc");
    std::fs::write(
        &bad,
        r#"{"models": {"x": {"plan_observation_limit": 400, "overrides": {"answer_haed": "…"}}}}"#,
    )
    .unwrap();
    let error = load_prompts(&bad).unwrap_err();
    assert!(
        error.message.contains("answer_haed"),
        "뜻밖의 오류: {}",
        error.message
    );
    std::fs::write(&bad, r#"{"models": {"x": {"label": "엑스"}}}"#).unwrap();
    let error = load_prompts(&bad).unwrap_err();
    assert!(
        error.message.contains("plan_observation_limit"),
        "뜻밖의 오류: {}",
        error.message
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn answer_combines_head_rules_and_tail() {
    // `ChatPrompts.answer`가 파이썬과 같은 순서로 붙는지 본다.
    let models_jsonc = models_file();
    let prompts = load_prompts(&models_jsonc).unwrap();
    let medgemma = &prompts["medgemma"];
    let text = medgemma.answer(
        "자료",
        "3-5문",
        true,
        true,
        &Vec::<String>::new(),
        false,
        false,
        false,
    );
    // Python은 전체를 `.format(length=...)`으로 채우므로 날 머리말이 아니라 채운 머리말로 시작한다.
    assert!(text.starts_with(&medgemma.answer_head.replace("{length}", "3-5문")));
    assert!(text.contains(&medgemma.web_rule));
    assert!(text.contains(&medgemma.symptom_rule));
    assert!(text.contains("[도구 결과]\n자료"));
    assert!(text.contains(&medgemma.answer_tail.replace("{length}", "3-5문")));
    assert!(text.contains("3-5문"));

    // 빠진 음식 + 술 주의 + 내 기록 + 마약류 꼬리표.
    let foods = vec!["우유".to_string()];
    let text = medgemma.answer("자료", "3-5문", false, false, &foods, true, true, true);
    assert!(text.contains("우유"));
    assert!(text.contains("Only describe the alcohol caution"));
    assert!(text.contains(&medgemma.record_rule));
    assert!(text.contains(&medgemma.narcotic_rule));
    // 술 주의가 없으면 음식 문장만 붙고 술 지시는 안 붙는다.
    let text = medgemma.answer("자료", "3-5문", false, false, &foods, false, false, false);
    assert!(text.contains("우유"));
    assert!(!text.contains("Only describe the alcohol caution"));
}

#[test]
fn prompts_not_found_names_the_model() {
    // 등록 안 된 모델은 다른 모델 프롬프트를 쓰지 않고 바로 실패한다.
    let error = prompts_not_found("없는모델");
    assert_eq!(error.code, "PROMPTS_NOT_FOUND");
    assert!(error.message.contains("없는모델"));
}

#[test]
fn pill_schema_lists_english_choices() {
    // 고르는 값은 영어 (`backend/app/rules/pill_match.py`의 `EN_*`와 같다).
    assert!(PILL_LOOK.contains("\"form\" (tablet / hard capsule / soft capsule)"));
    let schema = pill_look_schema();
    let enums: Vec<&str> = schema["properties"]["form"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(enums, ["tablet", "hard capsule", "soft capsule"]);
    assert_eq!(
        schema["required"],
        json!(["form", "shape", "colors", "imprint", "score_line"])
    );
    assert_eq!(schema["properties"]["colors"]["maxItems"], json!(2));
}
