//! 사람 약 실조회 포팅 테스트 (mock 기반, 네트워크·실키·실DB 금지).
//!
//! `resolve`(허가 → DUR → e약 적재 후 재조회)와 `combo-taboos`(DUR 실시간 조회)의
//! 분기 로직을 가짜 조회 함수로 검증한다. 실제 HTTP·DB는 쓰지 않으며,
//! mock 앱 HTTP 호출로 기존 동작(픽스처·404·501)도 그대로 둔다.

mod common;

use std::cell::RefCell;
use std::collections::HashMap;

use axum::http::StatusCode;

use common::{call, login_header};
use ufill::errors::AppError;
use ufill::providers::public_data::dur;
use ufill::schemas::drugs::{ComboTaboo, DrugDetail};
use ufill::services::drugs::{base_drug_name, get_combo_taboos_with, resolve_names, resolve_with};

/// 이름 → 약 번호 가짜 저장소. `lookup`이 넣은 것도 다시 보인다.
fn ids_in(store: &RefCell<HashMap<String, i64>>, names: Vec<String>) -> HashMap<String, i64> {
    names
        .into_iter()
        .filter_map(|n| store.borrow().get(&n).map(|id| (n.clone(), *id)))
        .collect()
}

/// 가짜 저장소를 보는 `resolve_with`용 조회 함수.
macro_rules! fake_ids {
    ($store:expr) => {
        |names: Vec<String>| {
            let store = &$store;
            async move { Ok::<_, AppError>(ids_in(store, names)) }
        }
    };
}

/// 사람 약 한 건. 품목기준코드만 바꾼다.
fn human_drug(id: i64, item_code: Option<&str>) -> DrugDetail {
    DrugDetail {
        id,
        kind: "human".to_string(),
        product_name: "예시약".to_string(),
        company_name: None,
        item_code: item_code.map(str::to_string),
        image_url: None,
        etc_otc: None,
        permit_status: None,
        narcotic_kind: None,
        ingredients: Vec::new(),
        efficacy_group: None,
        sections: Vec::new(),
        source: "mock".to_string(),
        updated_at: chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
    }
}

#[test]
fn 기본_이름에서_괄호와_꼬리밑줄을_뗀다() {
    for (name, want) in [
        ("무코스타정(레바미피드)_(0.1g/1정)", "무코스타정"),
        ("해열진통정 500mg (예시)", "해열진통정 500mg"),
        ("타이레놀_", "타이레놀"),
        ("게보린", "게보린"),
    ] {
        assert_eq!(base_drug_name(name), want, "{name}");
    }
}

#[test]
fn 후보_이름은_이름과_기본이름이다() {
    assert_eq!(resolve_names("게보린"), vec!["게보린".to_string()]);
    assert_eq!(
        resolve_names("무코스타정(레바미피드)_(0.1g/1정)"),
        vec![
            "무코스타정(레바미피드)_(0.1g/1정)".to_string(),
            "무코스타정".to_string(),
        ]
    );
}

#[tokio::test]
async fn 바로_찾으면_조회없이_끝난다() {
    let store = RefCell::new(HashMap::from([("타이레놀정".to_string(), 7)]));
    let called = RefCell::new(false);
    let lookup = |_: Vec<String>| {
        let called = &called;
        async move {
            *called.borrow_mut() = true;
            Ok(())
        }
    };
    let res = resolve_with("타이레놀정", fake_ids!(store), Some(lookup))
        .await
        .unwrap();
    assert_eq!(res.id, Some(7));
    assert!(!res.fetched);
    assert!(!*called.borrow());
}

#[tokio::test]
async fn 기본_이름으로도_찾는다() {
    let store = RefCell::new(HashMap::from([("무코스타정".to_string(), 9)]));
    let called = RefCell::new(false);
    let lookup = |_: Vec<String>| {
        let called = &called;
        async move {
            *called.borrow_mut() = true;
            Ok(())
        }
    };
    let res = resolve_with("무코스타정(레바미피드)", fake_ids!(store), Some(lookup))
        .await
        .unwrap();
    assert_eq!(res.id, Some(9));
    assert!(!res.fetched);
    assert!(!*called.borrow());
}

#[tokio::test]
async fn 조회함수가_없으면_id_없음이다() {
    let store = RefCell::new(HashMap::new());
    let res = resolve_with(
        "없는약",
        fake_ids!(store),
        None::<fn(Vec<String>) -> std::future::Ready<Result<(), AppError>>>,
    )
    .await
    .unwrap();
    assert!(res.id.is_none());
    assert!(!res.fetched);
}

#[tokio::test]
async fn 조회가_넣은_약은_다시_찾는다() {
    let store = RefCell::new(HashMap::new());
    let seen = RefCell::new(Vec::new());
    let lookup = |terms: Vec<String>| {
        let (store, seen) = (&store, &seen);
        async move {
            seen.borrow_mut().extend(terms.clone());
            for t in terms {
                store.borrow_mut().insert(t, 5);
            }
            Ok(())
        }
    };
    let res = resolve_with("새로운약", fake_ids!(store), Some(lookup))
        .await
        .unwrap();
    assert_eq!(res.id, Some(5));
    assert!(res.fetched);
    assert_eq!(*seen.borrow(), vec!["새로운약".to_string()]);
}

#[tokio::test]
async fn 조회_실패해도_죽지_않는다() {
    let store = RefCell::new(HashMap::new());
    let lookup = |_: Vec<String>| async { Err::<(), _>(AppError::internal()) };
    let res = resolve_with("없는약", fake_ids!(store), Some(lookup))
        .await
        .unwrap();
    assert!(res.id.is_none());
    assert!(res.fetched);
}

#[tokio::test]
async fn 한_글자는_조회하지_않는다() {
    let store = RefCell::new(HashMap::new());
    let called = RefCell::new(false);
    let lookup = |_: Vec<String>| {
        let called = &called;
        async move {
            *called.borrow_mut() = true;
            Ok(())
        }
    };
    let res = resolve_with("가", fake_ids!(store), Some(lookup))
        .await
        .unwrap();
    assert!(res.id.is_none());
    assert!(!res.fetched);
    assert!(!*called.borrow());
}

#[tokio::test]
async fn 병용금기_응답은_파이썬_형식이다() {
    let drug = human_drug(1, Some("12345"));
    let fetch = |id: i64, code: String| async move {
        assert_eq!(id, 1);
        assert_eq!(code, "12345");
        Ok((
            vec![ComboTaboo {
                ingredient: "와파린".to_string(),
                ingredient_en: Some("Warfarin".to_string()),
                reason: "출혈 위험".to_string(),
                products: vec!["와파린정".to_string()],
            }],
            3,
            true,
        ))
    };
    let res = get_combo_taboos_with(1, |_| async { Ok(Some(drug)) }, Some(fetch))
        .await
        .unwrap();
    assert_eq!(res.drug_id, 1);
    assert_eq!(res.item_code.as_deref(), Some("12345"));
    assert_eq!(res.source, "식약처 DUR 병용금기");
    assert_eq!(res.total_rows, 3);
    assert!(res.truncated);
    assert_eq!(res.items.len(), 1);
    assert_eq!(res.items[0].ingredient, "와파린");
    assert_eq!(res.items[0].products, vec!["와파린정".to_string()]);
}

#[tokio::test]
async fn 품목코드가_없으면_조회없이_빈_목록이다() {
    let drug = human_drug(2, None);
    let called = RefCell::new(false);
    let fetch = |_: i64, _: String| {
        let called = &called;
        async move {
            *called.borrow_mut() = true;
            Ok((Vec::new(), 0, false))
        }
    };
    let res = get_combo_taboos_with(2, |_| async { Ok(Some(drug)) }, Some(fetch))
        .await
        .unwrap();
    assert!(!*called.borrow());
    assert!(res.items.is_empty());
    assert_eq!(res.total_rows, 0);
    assert!(!res.truncated);
    assert!(res.item_code.is_none());
}

#[tokio::test]
async fn 없는_약은_404다() {
    let err =
        get_combo_taboos_with(
            7,
            |_| async { Ok(None) },
            None::<
                fn(
                    i64,
                    String,
                )
                    -> std::future::Ready<Result<(Vec<ComboTaboo>, i64, bool), AppError>>,
            >,
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "NOT_FOUND");
    assert_eq!(err.message, "약을 찾을 수 없습니다: 7");
}

#[tokio::test]
async fn 다른_종류는_404다() {
    let mut drug = human_drug(3, Some("999"));
    drug.kind = "animal".to_string();
    let err =
        get_combo_taboos_with(
            3,
            |_| async { Ok(Some(drug.clone())) },
            None::<
                fn(
                    i64,
                    String,
                )
                    -> std::future::Ready<Result<(Vec<ComboTaboo>, i64, bool), AppError>>,
            >,
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "NOT_FOUND");
}

#[tokio::test]
async fn 조회_실패는_그대로_전한다() {
    let drug = human_drug(1, Some("12345"));
    let fetch = |_: i64, _: String| async {
        Err::<(Vec<ComboTaboo>, i64, bool), _>(AppError::new(
            "PUBLIC_API_ERROR",
            "DUR API 호출 실패: Timeout",
            502,
        ))
    };
    let err = get_combo_taboos_with(1, |_| async { Ok(Some(drug)) }, Some(fetch))
        .await
        .unwrap_err();
    assert_eq!(err.code, "PUBLIC_API_ERROR");
    assert_eq!(err.status, 502);
}

#[test]
fn 병용금기는_성분별로_묶는다() {
    let rows = serde_json::json!([
        {"MIXTURE_INGR_KOR_NAME": "와파린", "MIXTURE_INGR_ENG_NAME": "Warfarin",
         "PROHBT_CONTENT": "출혈", "MIXTURE_ITEM_NAME": "와파린정"},
        {"MIXTURE_INGR_KOR_NAME": "와파린", "MIXTURE_INGR_ENG_NAME": "Warfarin",
         "PROHBT_CONTENT": "출혈", "MIXTURE_ITEM_NAME": "쿠마딘정"},
        {"MIXTURE_INGR_KOR_NAME": "아스피린", "MIXTURE_INGR_ENG_NAME": "",
         "PROHBT_CONTENT": "출혈", "MIXTURE_ITEM_NAME": "아스피린정"},
        {"MIXTURE_INGR_KOR_NAME": "", "PROHBT_CONTENT": "x", "MIXTURE_ITEM_NAME": "y"},
    ]);
    let grouped = dur::group_combo_taboos(rows.as_array().unwrap());
    assert_eq!(grouped.len(), 2);
    assert_eq!(grouped[0].ingredient, "아스피린");
    assert!(grouped[0].ingredient_en.is_none());
    assert_eq!(grouped[1].ingredient, "와파린");
    assert_eq!(
        grouped[1].products,
        vec!["와파린정".to_string(), "쿠마딘정".to_string()]
    );
}

#[tokio::test]
async fn mock_해석은_그대로다() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = login_header(&state, &app, "hong").await;
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/drugs/human/resolve",
        Some(&auth),
        Some(serde_json::json!({"name": "해열진통정 500mg (예시)"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], 1);
    assert_eq!(body["fetched"], false);
    let (status, body) = call(
        &app,
        "GET",
        "/api/v1/drugs/human/1/combo-taboos",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::from_u16(501).unwrap());
    assert_eq!(body["code"], "NOT_IMPLEMENTED");
    assert_eq!(
        body["message"],
        "병용금기 조회는 DUR API 설정(DUR_API_URL, DUR_API_KEY)이 필요합니다."
    );
}
