//! 복약 등록 동시저장 잠금·주의 prefetch 포팅.
//!
//! mock 기반만 둔다 (실서버·실키·네트워크 금지). Python
//! `services/medications.py`의 `_add_lock`과 `routers/medications.py`의
//! `caution_service.prefetch` 호출 위치에 대응한다.

mod common;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use ufill::repositories::medications::InMemoryMedicationsRepository;
use ufill::schemas::medications::MedicationCreate;
use ufill::services::mock_clients::{DrugCatalog, MockDrugCatalog};
use ufill::services::repos::Medications;

fn setup() -> (Arc<Medications>, DrugCatalog) {
    (
        Arc::new(Medications::Mock(Arc::new(Mutex::new(
            InMemoryMedicationsRepository::new(),
        )))),
        DrugCatalog::Mock(MockDrugCatalog::new()),
    )
}

fn direct(name: &str) -> MedicationCreate {
    MedicationCreate {
        drug_id: None,
        product_name: name.to_string(),
        time_slots: vec!["아침".to_string()],
        memo: None,
        dispense_date: String::new(),
        days_total: String::new(),
    }
}

/// 동시에 등록해도 id 발급→저장이 한 번에 묶여 id가 겹치지 않는다.
#[tokio::test]
async fn 동시등록_아이디겹치지않음() {
    let (repo, catalog) = setup();
    let catalog = Arc::new(catalog);
    let mut handles = Vec::new();
    for i in 0..16 {
        let repo = repo.clone();
        let catalog = catalog.clone();
        handles.push(tokio::spawn(async move {
            ufill::services::medications::add_medication(
                &repo,
                &catalog,
                "1",
                &direct(&format!("동시약{i}")),
            )
            .await
            .expect("등록")
        }));
    }
    let mut ids = Vec::new();
    for handle in handles {
        ids.push(handle.await.expect("태스크").item.id);
    }
    assert_eq!(ids.len(), 16);
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 16);
    let items = repo.list("1").await.expect("목록");
    assert_eq!(items.len(), 16);
}

/// 등록 후 prefetch는 mock에서 네트워크 없이 끝나고 저장소를 바꾸지 않는다.
#[tokio::test]
async fn 등록후_prefetch_죽지않음() {
    let (repo, catalog) = setup();
    ufill::services::medications::add_medication(&repo, &catalog, "1", &direct("직접약"))
        .await
        .expect("등록");
    ufill::services::medication_cautions::prefetch(&repo, &catalog, "1").await;
    let items = repo.list("1").await.expect("목록");
    assert_eq!(items.len(), 1);
    let body = ufill::services::medication_cautions::check_medications(&repo, &catalog, "1")
        .await
        .expect("주의");
    assert_eq!(body.med_count, 1);
}

/// 라우터 등록(201)도 prefetch 경로를 타며 mock에서는 그대로 둔다.
#[tokio::test]
async fn 라우터등록_prefetch경로통과() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "prefetch1").await;
    let body = serde_json::json!({
        "product_name": "직접약",
        "time_slots": ["아침"],
    });
    let (status, actual) =
        common::call(&app, "POST", "/api/v1/medications", Some(&auth), Some(body)).await;
    assert!(status.is_success(), "등록 실패: {status} {actual}");
    assert_eq!(actual["item"]["product_name"], "직접약");
}
