//! 적재 스크립트 6종의 공용 부분과 실행 로직. Python `backend/scripts/*.py`와 같다.
//!
//! `src/bin/ingest_*.rs`·`src/bin/backfill_*.rs`는 인자를 받아 여기를 부르는 얇은 껍질이다.
//! 이어하기(중단 후 재실행)는 저장소 조회(`is_up_to_date`·`has_drug`·
//! `start_page`·`--force`)로 유지한다.

use std::collections::HashSet;
use std::time::Instant;

use sqlx::Row;

use crate::{
    config::Settings,
    db::RepoError,
    errors::AppError,
    providers::{
        drug_label::{self, DrugLabelProvider},
        embedding::Embedding,
        public_data::{FetchedDrug as ProviderDrug, animal, dur, e_drug, pill_id::PillIdApiClient},
    },
    rag,
    repositories::drugs::{FetchedDrug as RepoDrug, FetchedSection, SqlDrugsRepository},
    repositories::pill_identities::SqlPillIdentitiesRepository,
};

/// 저장소 오류를 적재 오류로 바꾼다 (스크립트는 HTTP 형식이 아니라 종료 메시지만 쓴다).
fn db_err(e: RepoError) -> AppError {
    AppError::new("DB_ERROR", format!("DB 오류: {e}"), 500)
}

/// 출처별로 저장만 하고 임베딩하지 않는 항목. Python `drug_loader.SKIP_EMBED_BY_SOURCE`와 같다.
pub fn skip_embed_types(source: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    if source == dur::SOURCE {
        // 보관법은 검색에 쓸모가 적어 임베딩하지 않는다 (저장은 함).
        out.insert("보관법".to_string());
    } else if source == drug_label::PERMIT_SOURCE {
        // 허가정보는 약 하나가 70조각까지 나와 효능만 임베딩한다.
        for t in ["사용법", "주의사항", "부작용", "상호작용", "보관법"] {
            out.insert(t.to_string());
        }
    }
    out
}

/// 받은 약을 저장소 모양으로 바꾼다 (항목 필드가 같다).
pub fn to_repo_drug(d: ProviderDrug) -> RepoDrug {
    RepoDrug {
        item_code: d.item_code,
        product_name: d.product_name,
        company_name: d.company_name,
        image_url: d.image_url,
        updated_at: d.updated_at,
        sections: d
            .sections
            .into_iter()
            .map(|s| FetchedSection {
                section_type: s.section_type,
                body: s.body,
                source: s.source,
            })
            .collect(),
        ingredients: d.ingredients,
        efficacy_group: d.efficacy_group,
        etc_otc: d.etc_otc,
        narcotic_kind: d.narcotic_kind,
        permit_status: d.permit_status,
    }
}

/// `--help`·`-h`면 사용법을 보여주고 true를 돌려준다 (호출 쪽은 settings 읽기 전에 끝낸다).
/// Python `argparse --help` 자리: 도움말을 보려다 전체 적재가 도는 일을 막는다.
pub fn print_help_if_requested(args: &[String], usage: &str) -> bool {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{usage}");
        return true;
    }
    false
}

/// `--flag 값`·`--있는 그대로` 인자를 읽는다. Python `argparse`의 작은 부분이다.
pub fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

/// `--이름 값` 형태 값을 읽는다. 없으면 None.
pub fn opt(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .filter(|v| !v.starts_with("--"))
        .cloned()
}

/// 정수 인자를 읽는다. 없거나 숫자가 아니면 기본값.
pub fn int_opt(args: &[String], name: &str, default: i64) -> i64 {
    opt(args, name)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// 실DB 풀을 만든다. 못 붙으면 바로 설명하고 끝낸다.
pub async fn connect_pool(settings: &Settings) -> sqlx::PgPool {
    crate::db::connect(&settings.database_url)
        .await
        .unwrap_or_else(|err| {
            eprintln!("종료: DB에 붙지 못했습니다: {err}");
            std::process::exit(1);
        })
}

/// mock이면 적재를 거부한다. Python 스크립트 첫머리의 `SystemExit`과 같다.
pub fn require_real(part: &str, settings: &Settings, hint: &str) -> Result<(), AppError> {
    if settings.is_mock(part) {
        return Err(AppError::new(
            "MOCK_MODE",
            format!("임베딩이 mock입니다. {hint}"),
            1,
        ));
    }
    Ok(())
}

/// e약은요 적재. `--pages 0`이면 전체, `--name`으로 골라 받는다.
pub async fn run_e_drug(settings: &Settings, args: &[String]) -> Result<(), AppError> {
    require_real(
        "embedding",
        settings,
        ".env에 MOCK_EMBEDDING=true를 지우고(또는 false로) 임베딩 서버를 켜세요.",
    )?;
    let pages = int_opt(args, "--pages", 0);
    let mut page = int_opt(args, "--start-page", 1).max(1);
    let rows = int_opt(args, "--rows", 100).max(1);
    let name = opt(args, "--name");
    let force = flag(args, "--force");

    let api = e_drug::make_e_drug_client(settings)?;
    let embedder = crate::providers::embedding::make_embedding(settings);
    let pool = connect_pool(settings).await;
    let repo = SqlDrugsRepository::new(pool);

    let (mut saved, mut skipped, mut chunks_total) = (0i64, 0i64, 0i64);
    let started = Instant::now();
    loop {
        let result = api.fetch_page(page, rows, name.as_deref()).await?;
        if result.items.is_empty() {
            break;
        }
        let last_page = (result.total_count + rows - 1) / rows;
        for drug in result.items {
            if !force
                && repo
                    .is_up_to_date(&drug.item_code, drug.updated_at, e_drug::SOURCE)
                    .await
                    .map_err(db_err)?
            {
                skipped += 1;
                continue;
            }
            // 약 하나씩 커밋 (중간에 멈춰도 저장분은 남음). 저장소는 호출마다 커밋한다.
            let chunks = rag::indexer::build_chunk_vectors(
                &drug.product_name,
                &drug.sections,
                &embedder,
                &HashSet::new(),
            )
            .await?;
            let n = chunks.len() as i64;
            repo.save_drug("human", to_repo_drug(drug), e_drug::SOURCE, chunks)
                .await
                .map_err(db_err)?;
            saved += 1;
            chunks_total += n;
        }
        println!(
            "페이지 {page}/{last_page} 완료 · 저장 {saved} · 건너뜀 {skipped} · 청크 {chunks_total} · {:.0}초",
            started.elapsed().as_secs_f64(),
        );
        if page >= last_page
            || (pages > 0 && page - int_opt(args, "--start-page", 1).max(1) + 1 >= pages)
        {
            break;
        }
        page += 1;
    }
    println!("끝: 저장 {saved}건, 건너뜀 {skipped}건, 청크 {chunks_total}개");
    Ok(())
}

/// DUR 품목정보 적재. e약은요에 없는 약을 보강한다.
pub async fn run_dur(settings: &Settings, args: &[String]) -> Result<(), AppError> {
    require_real(
        "embedding",
        settings,
        ".env에 MOCK_EMBEDDING=false를 넣고 임베딩 서버를 켜세요.",
    )?;
    let pages = int_opt(args, "--pages", 0);
    let mut page = int_opt(args, "--start-page", 1).max(1);
    let rows = int_opt(args, "--rows", 100).max(1);
    let force = flag(args, "--force");

    let api = dur::make_dur_client(settings)?;
    let embedder = crate::providers::embedding::make_embedding(settings);
    let pool = connect_pool(settings).await;
    let repo = SqlDrugsRepository::new(pool);

    println!("유형별 상세(임부금기·노인주의 등) 받는 중…");
    let details = api.fetch_details(None, 500).await?;
    println!("상세 {}개 품목분 받음", details.len());

    let skip = skip_embed_types(dur::SOURCE);
    let (mut saved, mut skipped, mut chunks_total) = (0i64, 0i64, 0i64);
    let started = Instant::now();
    loop {
        let result = api.fetch(dur::LIST_OP, page, rows, None, None).await?;
        if result.items.is_empty() {
            break;
        }
        let last_page = (result.total_count + rows - 1) / rows;
        for item in result.items {
            let code = dur::get(&item, "ITEM_SEQ");
            let drug = dur::build_drug(&item, details.get(&code).map(Vec::as_slice).unwrap_or(&[]));
            if drug.item_code.is_empty() {
                continue;
            }
            if !force
                && repo
                    .is_up_to_date(&drug.item_code, None, dur::SOURCE)
                    .await
                    .map_err(db_err)?
            {
                skipped += 1;
                continue;
            }
            let drug = repo
                .sections_to_store(to_repo_drug(drug), dur::SOURCE)
                .await
                .map_err(db_err)?;
            let chunks = rag::indexer::build_chunk_vectors(
                &drug.product_name,
                &drug
                    .sections
                    .iter()
                    .map(|s| crate::schemas::drugs::DrugSection {
                        section_type: s.section_type.clone(),
                        body: s.body.clone(),
                        source: s.source.clone(),
                    })
                    .collect::<Vec<_>>(),
                &embedder,
                &skip,
            )
            .await?;
            let n = chunks.len() as i64;
            repo.save_drug("human", drug, dur::SOURCE, chunks)
                .await
                .map_err(db_err)?;
            saved += 1;
            chunks_total += n;
        }
        println!(
            "페이지 {page}/{last_page} 완료 · 저장 {saved} · 건너뜀 {skipped} · 청크 {chunks_total} · {:.0}초",
            started.elapsed().as_secs_f64(),
        );
        if page >= last_page
            || (pages > 0 && page - int_opt(args, "--start-page", 1).max(1) + 1 >= pages)
        {
            break;
        }
        page += 1;
    }
    println!("끝: 저장 {saved}건, 건너뜀 {skipped}건, 청크 {chunks_total}개");
    Ok(())
}
/// CSV 바이트를 읽는다. UTF-8(BOM 포함)이면 그대로, 아니면 cp949로 푼다.
/// Python `animal_csv.read_rows`의 인코딩 순서와 같다.
pub fn decode_csv(raw: &[u8]) -> Result<String, AppError> {
    if let Ok(text) = std::str::from_utf8(raw) {
        return Ok(text.strip_prefix('\u{feff}').unwrap_or(text).to_string());
    }
    let (text, _, failed) = encoding_rs::EUC_KR.decode(raw);
    if failed {
        return Err(AppError::new(
            "CSV_ENCODING",
            "CSV 인코딩을 알 수 없습니다 (UTF-8·cp949가 아님).",
            400,
        ));
    }
    Ok(text.into_owned())
}

/// 동물용 약 CSV 적재. `--no-embed`면 저장만 한다.
pub async fn run_animal_csv(settings: &Settings, args: &[String]) -> Result<(), AppError> {
    let path = opt(args, "--csv").or_else(|| args.iter().find(|a| !a.starts_with("--")).cloned());
    let Some(path) = path else {
        return Err(AppError::new(
            "ARGS",
            "CSV 경로를 주세요: ingest_animal_csv <csv> [--no-embed]",
            2,
        ));
    };
    let no_embed = flag(args, "--no-embed");
    let force = flag(args, "--force");
    let unlisted = flag(args, "--unlisted");
    if unlisted && force {
        return Err(AppError::new(
            "ARGS",
            "--unlisted와 --force를 같이 쓰면 2023 목록에 있는 약까지 '없음'으로 덮어씁니다.",
            2,
        ));
    }
    let raw = std::fs::read(&path)
        .map_err(|e| AppError::new("CSV_READ", format!("CSV를 읽지 못했습니다: {e}"), 400))?;
    let text = decode_csv(&raw)?;
    let status = if unlisted {
        animal::UNLISTED
    } else {
        animal::LISTED
    };
    let drugs = animal::parse_csv_text(&text, Some(status));
    println!("CSV에서 약 {}건 읽음 (의료기기 제외)", drugs.len());

    let pool = connect_pool(settings).await;
    let repo = SqlDrugsRepository::new(pool.clone());
    let (mut saved, mut skipped) = (0i64, 0i64);
    for (i, d) in drugs.iter().enumerate() {
        if !force && repo.has_drug(&d.item_code).await.map_err(db_err)? {
            skipped += 1;
            continue;
        }
        repo.save_drug("animal", to_repo_drug(d.clone()), animal::SOURCE, vec![])
            .await
            .map_err(db_err)?;
        saved += 1;
        if (i + 1) % 500 == 0 {
            println!("저장 {saved} · 건너뜀 {skipped} / {}", drugs.len());
        }
    }
    // 2019 자료로 먼저 저장된 약은 '없음'으로 들어가 있다 → 2023 목록에 있으면 '있음'으로 고친다.
    if !unlisted {
        let codes: Vec<String> = drugs.iter().map(|d| d.item_code.clone()).collect();
        let mut fixed = 0i64;
        for chunk in codes.chunks(500) {
            let n = sqlx::query("UPDATE drugs SET permit_status = $2 WHERE item_code = ANY($1) AND permit_status IS DISTINCT FROM $2")
                .bind(chunk)
                .bind(animal::LISTED)
                .execute(&pool)
                .await
                .map_err(|e| db_err(e.into()))?;
            fixed += n.rows_affected() as i64;
        }
        if fixed > 0 {
            println!(
                "이미 있던 약 {fixed}건의 허가 상태를 '{}'으로 고침",
                animal::LISTED
            );
        }
    }
    println!("1단계 끝: 저장 {saved} · 건너뜀(이미 있음) {skipped}");

    // 저장만 하고 끝낼 때는 임베딩 설정을 보지 않는다 (Python과 같은 순서).
    if no_embed {
        return Ok(());
    }
    require_real(
        "embedding",
        settings,
        ".env에 MOCK_EMBEDDING=false를 넣고 임베딩 서버를 켜세요.",
    )?;
    embed_missing(
        &pool,
        &crate::providers::embedding::make_embedding(settings),
    )
    .await
}

/// 청크가 없는 동물용 약 항목을 64건씩 임베딩해 저장한다. 멈춰도 다시 실행하면 이어서 진행.
pub async fn embed_missing(pool: &sqlx::PgPool, embedder: &Embedding) -> Result<(), AppError> {
    let mut done = 0i64;
    let started = Instant::now();
    loop {
        let rows = sqlx::query(
            r#"SELECT s.id AS id, s.section_type AS section_type, s.body AS body, d.product_name AS product_name
                FROM drug_sections s JOIN drugs d ON d.id = s.drug_id
                WHERE s.source = $1
                AND NOT EXISTS (SELECT 1 FROM drug_chunks c WHERE c.section_id = s.id)
                ORDER BY s.id LIMIT 64"#,
        )
        .bind(animal::SOURCE)
        .fetch_all(pool)
        .await
        .map_err(|e| db_err(e.into()))?;
        if rows.is_empty() {
            break;
        }
        let mut items: Vec<(i32, String, String)> = Vec::new();
        for r in &rows {
            let sid: i32 = r
                .try_get("id")
                .map_err(|e| AppError::new("DB_READ", format!("행 읽기 실패: {e}"), 500))?;
            let st: String = r
                .try_get("section_type")
                .map_err(|e| AppError::new("DB_READ", format!("행 읽기 실패: {e}"), 500))?;
            let name: String = r
                .try_get("product_name")
                .map_err(|e| AppError::new("DB_READ", format!("행 읽기 실패: {e}"), 500))?;
            let body: String = r
                .try_get("body")
                .map_err(|e| AppError::new("DB_READ", format!("행 읽기 실패: {e}"), 500))?;
            for c in
                rag::chunker::chunk_text(&body, rag::chunker::MAX_CHARS, rag::chunker::OVERLAP)?
            {
                items.push((sid, rag::indexer::embedding_input(&name, &st, &c), c));
            }
        }
        let texts: Vec<String> = items.iter().map(|(_, t, _)| t.clone()).collect();
        let vectors = embedder.embed(&texts).await?;
        for ((sid, _, body), embedding) in items.into_iter().zip(vectors) {
            let embedding = pgvector::Vector::from(embedding);
            sqlx::query(
                "INSERT INTO drug_chunks (section_id, body, embedding) VALUES ($1, $2, $3)",
            )
            .bind(sid)
            .bind(body)
            .bind(embedding)
            .execute(pool)
            .await
            .map_err(|e| db_err(e.into()))?;
        }
        done += rows.len() as i64;
        println!("임베딩 {done}건 · {:.0}초", started.elapsed().as_secs_f64());
    }
    println!("2단계 끝: 임베딩 {done}건");
    Ok(())
}

/// 낱알식별 전체 받기. 멈춘 쪽은 `--start-page`로 이어서.
pub async fn run_pill_id(settings: &Settings, args: &[String]) -> Result<(), AppError> {
    if settings.pill_id_api_key.is_empty() {
        return Err(AppError::new(
            "CONFIG_MISSING",
            "backend/.env에 PILL_ID_API_KEY가 없습니다.",
            1,
        ));
    }
    let start_page = int_opt(args, "--start-page", 1).max(1);
    let pool = connect_pool(settings).await;
    let client = PillIdApiClient::new(
        &settings.pill_id_api_url,
        &settings.pill_id_api_key,
        settings.request_timeout_seconds,
    );
    let repo = SqlPillIdentitiesRepository::new(pool);
    // Python `pill_photo.PAGE_ROWS`=500과 같다.
    let live = crate::providers::public_data::pill_id::PillIdClient::Live(client);
    let saved = crate::services::pill_photo::refresh_all(&live, &repo, 500, start_page).await?;
    println!("낱알식별 저장 {saved}건");
    Ok(())
}

/// 빈 성분 채우기. 두 곳에서 못 찾은 약은 비워 두어 다음 실행 때 다시 본다.
pub async fn run_backfill_ingredients(
    settings: &Settings,
    args: &[String],
) -> Result<(), AppError> {
    run_backfill(settings, args, "ingredients").await
}

/// 빈 마약류 구분 채우기. 못 찾은 약은 NULL로 두어 다음 실행 때 다시 본다.
pub async fn run_backfill_narcotic(settings: &Settings, args: &[String]) -> Result<(), AppError> {
    run_backfill(settings, args, "narcotic").await
}

async fn run_backfill(settings: &Settings, args: &[String], what: &str) -> Result<(), AppError> {
    let label = drug_label::make_drug_label(settings);
    let DrugLabelProvider::Live(inner) = &label else {
        return Err(AppError::new(
            "MOCK_MODE",
            "식약처 약 설명서가 mock입니다. .env의 MOCK_WEB을 false로 하고 DATA_GO_KR_API_KEY를 넣어 주세요.",
            1,
        ));
    };
    let limit = int_opt(args, "--limit", 0);
    let workers = int_opt(args, "--workers", 4).max(1) as usize;
    let pool = connect_pool(settings).await;

    // LIMIT는 바인딩하면 NULL 처리(`LIMIT NULL`은 무제한이 아님)가 달라져 리터럴 두 개로 나눈다.
    let base = "SELECT id, item_code FROM drugs WHERE kind = 'human' AND item_code IS NOT NULL AND item_code <> ''";
    let cond = if what == "ingredients" {
        " AND (ingredients IS NULL OR cardinality(ingredients) = 0)"
    } else {
        " AND narcotic_kind IS NULL"
    };
    let mut qb = sqlx::QueryBuilder::new(format!("{base}{cond} ORDER BY id"));
    if limit > 0 {
        qb.push(" LIMIT ");
        qb.push_bind(limit);
    }
    let rows = qb
        .build()
        .fetch_all(&pool)
        .await
        .map_err(|e| db_err(e.into()))?;
    let targets: Vec<(i32, String)> = rows
        .iter()
        .map(|r| {
            let id: i32 = r.try_get("id").unwrap_or(0);
            let code: String = r.try_get("item_code").unwrap_or_default();
            (id, code)
        })
        .collect();
    println!("확인할 약 {}개", targets.len());

    // 동시에 조회하되 순서는 유지한다 (Python `ThreadPoolExecutor.map`과 같다).
    // 스레드를 새로 내지 않고 같은 작업 안에서 함께 폴링한다.
    let is_ingredients = what == "ingredients";
    let (mut found, mut narcotic, mut missed) = (0i64, 0i64, 0i64);
    for chunk in targets.chunks(workers.max(1)) {
        let results: Vec<(i32, Option<String>)> =
            futures_util::future::join_all(chunk.iter().map(|(id, code)| async move {
                let value = if is_ingredients {
                    inner.ingredients_of(code).await.map(|v| v.join("|"))
                } else {
                    inner.narcotic_kind(code).await
                };
                (*id, value)
            }))
            .await;
        for (id, value) in results {
            match value {
                Some(v) if !v.is_empty() => {
                    if what == "ingredients" {
                        let names: Vec<String> = v
                            .split('|')
                            .map(|s| s.chars().take(200).collect())
                            .collect();
                        sqlx::query("UPDATE drugs SET ingredients = $2 WHERE id = $1")
                            .bind(id)
                            .bind(names)
                            .execute(&pool)
                            .await
                            .map_err(|e| db_err(e.into()))?;
                    } else {
                        let kind: String = v.chars().take(20).collect();
                        if !kind.is_empty() {
                            narcotic += 1;
                        }
                        sqlx::query("UPDATE drugs SET narcotic_kind = $2 WHERE id = $1")
                            .bind(id)
                            .bind(kind)
                            .execute(&pool)
                            .await
                            .map_err(|e| db_err(e.into()))?;
                    }
                    found += 1;
                }
                _ => missed += 1,
            }
        }
        let done = found + missed;
        if done % 50 < chunk.len() as i64 {
            println!("{done}/{} (채움 {found} · 못 찾음 {missed})", targets.len());
        }
    }
    println!(
        "끝: 채움 {found} · 그중 마약류 {narcotic} · 못 찾음 {missed} (못 찾은 약은 다음 실행 때 다시 봄)"
    );
    Ok(())
}
