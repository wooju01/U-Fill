//! 설정 로딩 테스트. `parity/env.md` 동결본을 기준으로 한다.

use std::collections::HashMap;

use ufill::config::{ConfigError, MOCK_PARTS, Settings, find_dotenv_in};

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// 전부 mock 켠 최소 설정 (Python `conftest.py`와 같은 조건).
fn mock_vars() -> HashMap<String, String> {
    vars(&[
        (
            "DATABASE_URL",
            "postgresql+psycopg://test:test@localhost:5432/test",
        ),
        ("LLM_BASE_URL", "http://localhost:8080/v1"),
        ("JWT_SECRET_KEY", "test-only-secret"),
        ("EMBEDDING_DIM", "8"),
        ("REQUEST_TIMEOUT_SECONDS", "1"),
        ("MOCK_LLM", "true"),
        ("MOCK_EMBEDDING", "true"),
        ("MOCK_DRUG_DB", "true"),
        ("MOCK_WEB", "true"),
        ("MOCK_OCR", "true"),
        ("MOCK_PHARMACY", "true"),
        ("MOCK_VISION", "true"),
        ("USE_MOCK_DB", "true"),
    ])
}

#[test]
fn mock_parts_all_on() {
    let s = Settings::from_map(&mock_vars(), false).unwrap();
    assert_eq!(s.mock_parts(), MOCK_PARTS.to_vec());
    for part in MOCK_PARTS {
        assert!(s.is_mock(part), "{part}는 mock이어야 한다");
    }
}

#[test]
fn db_max_connections_defaults_to_python_total() {
    // 기본 15 = Python pool 5 + overflow 10 총량. `DB_MAX_CONNECTIONS`으로 바꾼다.
    let s = Settings::from_map(&mock_vars(), false).unwrap();
    assert_eq!(s.db_max_connections, 15);

    let mut v = mock_vars();
    v.insert("DB_MAX_CONNECTIONS".into(), "5".into());
    let s = Settings::from_map(&v, false).unwrap();
    assert_eq!(s.db_max_connections, 5);
}

#[test]
fn answer_temperature_defaults_to_python_value() {
    // 운영 기본값 0.2 (Python 답쓰기 고정값과 같음). `U_FILL_ANSWER_TEMPERATURE`로만 바꾼다.
    let s = Settings::from_map(&mock_vars(), false).unwrap();
    assert_eq!(s.answer_temperature, 0.2);

    let mut v = mock_vars();
    v.insert("U_FILL_ANSWER_TEMPERATURE".into(), "0.0".into());
    let s = Settings::from_map(&v, false).unwrap();
    assert_eq!(s.answer_temperature, 0.0);
}

#[test]
fn database_url_strips_psycopg() {
    // sqlx는 `postgresql+psycopg://`를 못 받으므로 `+psycopg`를 떼고 읽는다.
    let s = Settings::from_map(&mock_vars(), false).unwrap();
    assert_eq!(s.database_url, "postgresql://test:test@localhost:5432/test");

    let mut v = mock_vars();
    v.insert(
        "DATABASE_URL".into(),
        "postgresql://a:b@localhost:5432/x".into(),
    );
    let s = Settings::from_map(&v, false).unwrap();
    assert_eq!(s.database_url, "postgresql://a:b@localhost:5432/x");
}

#[test]
fn embedding_follows_llm_when_unset() {
    // 임베딩을 따로 정하지 않았으면 MOCK_LLM을 따른다.
    let mut v = mock_vars();
    v.remove("MOCK_EMBEDDING");
    let s = Settings::from_map(&v, false).unwrap();
    assert!(s.is_mock("embedding"));

    v.insert("MOCK_LLM".into(), "false".into());
    let s = Settings::from_map(&v, false).unwrap();
    assert!(!s.is_mock("embedding"));
    assert!(!s.is_mock("llm"));
}

#[test]
fn legacy_aliases_still_read() {
    // 예전 이름(USE_MOCK_LLM·USE_MOCK_WEB)도 그대로 읽는다.
    let mut v = mock_vars();
    v.remove("MOCK_LLM");
    v.remove("MOCK_WEB");
    v.insert("USE_MOCK_LLM".into(), "true".into());
    v.insert("USE_MOCK_WEB".into(), "true".into());
    let s = Settings::from_map(&v, false).unwrap();
    assert!(s.is_mock("llm"));
    assert!(s.is_mock("web"));
}

#[test]
fn defaults_match_parity_table() {
    let s = Settings::from_map(&mock_vars(), false).unwrap();
    assert_eq!(s.chat_max_tokens, 512);
    assert_eq!(s.ocr_model, "datalab-to/surya-ocr-2.5");
    assert_eq!(s.vision_model, "qwen35");
    assert_eq!(s.web_search_provider, "wikipedia");
    assert_eq!(s.web_search_max_results, 3);
    assert_eq!(s.jwt_expire_minutes, 60);
    assert_eq!(s.jwt_absolute_lifetime_hours, 24);
    assert_eq!(s.log_level, "INFO");
    assert!(!s.enable_plant);
    assert!(s.use_mock_db);
}

#[test]
fn missing_required_names_each_var() {
    let err = Settings::from_map(&HashMap::new(), true).unwrap_err();
    let ConfigError::Missing {
        names,
        no_dotenv_file,
    } = err
    else {
        panic!("필수값 누락 오류여야 한다");
    };
    for name in [
        "DATABASE_URL",
        "LLM_BASE_URL",
        "JWT_SECRET_KEY",
        "EMBEDDING_DIM",
        "REQUEST_TIMEOUT_SECONDS",
    ] {
        assert!(
            names.contains(&name.to_string()),
            "{name}가 빠져 있다고 해야 한다"
        );
    }
    // `.env` 파일이 없으면 복사 안내가 붙는다 (Python 종료 메시지와 같은 취지).
    assert!(no_dotenv_file);
    let msg = ConfigError::Missing {
        names,
        no_dotenv_file,
    }
    .to_string();
    assert!(msg.contains(".env.example"), "안내: {msg}");
}

#[test]
fn invalid_values_exit_instead_of_defaults() {
    // 형식이 올바르지 않으면 조용히 기본값으로 넘기지 않고 종료한다 (Python 검증 오류와 동일).
    for (key, bad) in [
        ("EMBEDDING_DIM", "abc"),
        ("EMBEDDING_DIM", "0"),
        ("REQUEST_TIMEOUT_SECONDS", "xyz"),
        ("MOCK_LLM", "maybe"),
        ("MOCK_EMBEDDING", "maybe"),
        ("WEB_SEARCH_PROVIDER", "google"),
        ("CHAT_MAX_TOKENS", "많이"),
    ] {
        let mut v = mock_vars();
        v.insert(key.to_string(), bad.to_string());
        let err = Settings::from_map(&v, false).unwrap_err();
        let ConfigError::Invalid { name, .. } = err else {
            panic!("{key}={bad}는 형식 오류여야 한다");
        };
        assert_eq!(name, key);
    }
}

#[test]
fn photo_initial_absent_is_none() {
    // 시작 상한을 안 적으면 None (게이트가 코어 수로 계산한다).
    let s = Settings::from_map(&mock_vars(), false).unwrap();
    assert_eq!(s.photo_initial_concurrent, None);

    let mut v = mock_vars();
    v.insert("PHOTO_INITIAL_CONCURRENT".into(), "6".into());
    let s = Settings::from_map(&v, false).unwrap();
    assert_eq!(s.photo_initial_concurrent, Some(6));

    // 비워 두면 없는 것으로 본다.
    v.insert("PHOTO_INITIAL_CONCURRENT".into(), "".into());
    let s = Settings::from_map(&v, false).unwrap();
    assert_eq!(s.photo_initial_concurrent, None);
}

#[test]
fn find_dotenv_reads_same_file_from_backend_rs() {
    // 실행 위치가 달라도 같은 `.env` 파일을 쓴다.
    let probe = std::env::temp_dir().join(format!("ufill-dotenv-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&probe);
    let backend = probe.join("backend");
    let backend_rs = probe.join("backend-rs");
    std::fs::create_dir_all(&backend).unwrap();
    std::fs::create_dir_all(&backend_rs).unwrap();
    let dotenv = backend.join(".env");
    std::fs::write(
        &dotenv,
        "DATABASE_URL=postgresql://a:b@localhost:5432/x\n\
         LLM_BASE_URL=http://localhost:8080/v1\n\
         JWT_SECRET_KEY=dotenv-probe\n\
         EMBEDDING_DIM=1024\n\
         REQUEST_TIMEOUT_SECONDS=1\n\
         MOCK_LLM=true\n",
    )
    .unwrap();

    assert_eq!(find_dotenv_in(&backend), Some(dotenv.clone()));
    assert_eq!(find_dotenv_in(&backend_rs), Some(dotenv.clone()));
    assert_eq!(find_dotenv_in(&probe), Some(dotenv.clone()));

    let s = Settings::from_dotenv(&dotenv).unwrap();
    assert_eq!(s.jwt_secret_key, "dotenv-probe");
    assert!(s.is_mock("llm"));
    assert_eq!(s.database_url, "postgresql://a:b@localhost:5432/x");

    let _ = std::fs::remove_dir_all(&probe);
}
