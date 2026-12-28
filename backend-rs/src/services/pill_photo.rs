//! 알약 사진으로 약 찾기 (식약처 의약품 낱알식별 정보 + Qwen2.5-VL 3B).
//!
//! 흐름 (사용자 승인 계획):
//! 1. 앞면(필수)·뒷면(선택) 사진에서 각인·모양·색·분할선·제형을 읽는다 (Qwen2.5-VL, 약 이름은 묻지 않음)
//! 2. 우리 DB의 낱알식별 정보에서 후보를 찾는다 — 각인을 읽었으면 각인(pg_trgm)으로, 못 읽었으면 모양·색으로 거른다
//! 3. 규칙(`rules::pill_match`)이 일치도를 매겨 5개까지 보여 준다
//! 4. 가장 잘 맞는 약이 60점 미만이고 마지막으로 전체를 받은 지 7일이 지났으면 뒤에서 전체를 다시 받는다 (화면은 지금 결과를 바로)
//!
//! 낱알식별 API는 각인·모양·색으로 거르지 못해서(실측) 사진마다 부르지 않고 전체를 DB에 받아 둔다.
//!
//! Python `services/pill_photo.py`의 Rust 대응이다.
//! 비전 읽기는 `providers::vision` 기존 것을 쓴다.
//! 사진 크기 맞추기(Python `prepare_image`: 긴 쪽 1024px JPEG)는
//! `services::images::prepare_qwen` 작업자가 두면 여기서 감싼다 — 아직 없어 원본 바이트를 그대로 비전에 넘긴다.
//! (`QwenVision`도 지금은 원본 바이트를 그대로 보낸다.)

use std::collections::HashSet;

use chrono::{DateTime, Utc};

use crate::{
    errors::AppError,
    providers::{
        public_data::pill_id::{MockPillIdClient, PillIdClient},
        vision::Vision,
    },
    repositories::pill_identities::{
        InMemoryPillIdentitiesRepository, PillIdentitiesRepository, SqlPillIdentitiesRepository,
    },
    rules::pill_match::{self, Look, Pill},
    schemas::{
        common::default_disclaimer,
        pill::{PillCandidate, PillIdentifyResponse, PillIdentity, PillLook},
    },
};

/// 화면에 보여 줄 후보 수.
pub const TOP_N: usize = 5;
/// 각인 없이 모양·색으로 거를 때 가져와 점수를 매길 최대 수 (이름순 앞 100개만 보면 엉뚱한 약만 남음 — 실측).
pub const LOOK_LIMIT: i64 = 3000;
/// 전체 받기 한 페이지 건수 (API 최대 500, 실측).
pub const PAGE_ROWS: i64 = 500;

/// 후보 찾기에 필요한 저장소 동작. Python `PillRepo` 그대로다.
///
/// SQL 저장소는 비동기라 라우터(8단계)에서 직접 가져와 `rank_candidates`·`build_response`를 쓰고,
/// 여기서는 메모리 저장소(테스트·mock)가 바로 쓴다.
pub trait PillPhotoRepo {
    /// 각인 키들로 후보를 찾는다 (Python `find_by_imprint`).
    fn imprint_candidates(&self, keys: &[String]) -> Vec<PillIdentity>;
    /// 모양·색으로 후보를 찾는다 (Python `find_by_look`).
    fn look_candidates(
        &self,
        shapes: &[String],
        colors: &[String],
        limit: i64,
    ) -> Vec<PillIdentity>;
    /// 저장된 건수를 돌린다 (Python `count`).
    fn stored_count(&self) -> i64;
    /// 마지막으로 전체를 받고 끝낸 시각을 돌린다. 없으면 `None`이다 (Python `last_refresh`).
    fn refreshed_at(&self) -> Option<DateTime<Utc>>;
}

impl PillPhotoRepo for InMemoryPillIdentitiesRepository {
    /// 상한을 두지 않는다 (Python `find_by_imprint(keys)`와 같다).
    fn imprint_candidates(&self, keys: &[String]) -> Vec<PillIdentity> {
        self.find_by_imprint(keys, i64::MAX)
    }

    fn look_candidates(
        &self,
        shapes: &[String],
        colors: &[String],
        limit: i64,
    ) -> Vec<PillIdentity> {
        self.find_by_look(shapes, colors, limit)
    }

    fn stored_count(&self) -> i64 {
        self.count()
    }

    fn refreshed_at(&self) -> Option<DateTime<Utc>> {
        self.last_refresh()
    }
}

/// 전체 받기에 필요한 저장소 동작 (비동기).
/// 뒤에서 실행(`tokio::spawn`)할 수 있게 결과는 `Send`다.
pub trait PillPhotoStore {
    /// 품목일련번호가 같으면 덮어쓴다. 저장한 건수를 돌린다 (Python `upsert_many`).
    fn store_many(
        &self,
        pills: Vec<PillIdentity>,
    ) -> impl std::future::Future<Output = Result<i64, AppError>> + std::marker::Send;
    /// 전체 받기를 끝낸 기록을 남긴다 (Python `record_refresh`).
    fn mark_refreshed(
        &self,
        total: i64,
    ) -> impl std::future::Future<Output = Result<(), AppError>> + std::marker::Send;
}

impl PillPhotoStore for InMemoryPillIdentitiesRepository {
    async fn store_many(&self, pills: Vec<PillIdentity>) -> Result<i64, AppError> {
        Ok(self.upsert_many(pills))
    }

    async fn mark_refreshed(&self, total: i64) -> Result<(), AppError> {
        self.record_refresh(total);
        Ok(())
    }
}

impl PillPhotoStore for SqlPillIdentitiesRepository {
    async fn store_many(&self, pills: Vec<PillIdentity>) -> Result<i64, AppError> {
        self.upsert_many(pills)
            .await
            .map_err(|_| AppError::internal())
    }

    async fn mark_refreshed(&self, total: i64) -> Result<(), AppError> {
        self.record_refresh(total)
            .await
            .map_err(|_| AppError::internal())
    }
}

/// 낱알식별 정보 받기에 필요한 클라이언트 동작. Python `PillIdClient` 그대로다.
/// 뒤에서 실행(`tokio::spawn`)할 수 있게 결과는 `Send`다.
pub trait PillIdFetch {
    /// `page`번째 페이지(1부터)를 받는다. (전체 건수, 이 페이지의 약)을 돌려준다 (Python `fetch_page`).
    fn fetch_pill_page(
        &self,
        page: i64,
        rows: i64,
    ) -> impl std::future::Future<Output = Result<(i64, Vec<PillIdentity>), AppError>> + std::marker::Send;
}

impl PillIdFetch for PillIdClient {
    async fn fetch_pill_page(
        &self,
        page: i64,
        rows: i64,
    ) -> Result<(i64, Vec<PillIdentity>), AppError> {
        match self {
            Self::Mock => Ok(MockPillIdClient::fetch_page(page, rows)),
            Self::Live(inner) => inner.fetch_page(page, rows).await,
        }
    }
}

/// 스키마 생김새 → 규칙 생김새 (규칙은 스키마를 쓰지 않아 값만 받는다).
fn to_look(look: &PillLook) -> Look {
    Look {
        imprint: look.imprint.clone(),
        shape: look.shape.clone(),
        color: look.color.clone(),
        line: look.line.clone(),
        form: look.form.clone(),
    }
}

/// 스키마 낱알식별 정보 → 규칙 비교용 (규칙은 스키마를 쓰지 않아 값만 받는다).
fn to_pill(p: &PillIdentity) -> Pill {
    Pill {
        print_front: p.print_front.clone(),
        print_back: p.print_back.clone(),
        drug_shape: p.drug_shape.clone(),
        color_front: p.color_front.clone(),
        color_back: p.color_back.clone(),
        line_front: p.line_front.clone(),
        line_back: p.line_back.clone(),
        form_name: p.form_name.clone(),
    }
}

/// 이미 가져온 후보들에 점수를 매겨 일치도 순 상위 5개를 고른다.
/// SQL 경로는 라우터가 비동기로 가져와 이 함수를 쓴다.
pub fn rank_candidates(
    found: Vec<PillIdentity>,
    front: &Look,
    back: Option<&Look>,
) -> Vec<PillCandidate> {
    let mut scored: Vec<PillCandidate> = found
        .into_iter()
        .map(|p| {
            let m = pill_match::score_pill(front, back, &to_pill(&p));
            PillCandidate {
                item_seq: p.item_seq.clone(),
                item_name: p.item_name.clone(),
                entp_name: p.entp_name.clone(),
                image_url: p.image_url.clone(),
                chart: p.chart.clone(),
                print_front: p.print_front.clone(),
                print_back: p.print_back.clone(),
                drug_shape: p.drug_shape.clone(),
                color_front: p.color_front.clone(),
                color_back: p.color_back.clone(),
                form_name: p.form_name.clone(),
                score: m.score,
                matched: m.matched.clone(),
                different: m.different.clone(),
            }
        })
        .collect();
    scored.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.item_name.cmp(&b.item_name))
    });
    scored.truncate(TOP_N);
    scored
}

/// (일치도 순 후보 5개, 각인 없이 모양·색으로만 찾았는지).
pub fn find_candidates<R: PillPhotoRepo>(
    repo: &R,
    front: &PillLook,
    back: Option<&PillLook>,
) -> (Vec<PillCandidate>, bool) {
    let f = to_look(front);
    let b = back.map(to_look);
    if pill_match::has_imprint(&f, b.as_ref()) {
        // 앞에서부터 겹치지 않게 (Python `dict.fromkeys`와 같다).
        let mut keys: Vec<String> = Vec::new();
        let raw = [
            pill_match::imprint_key(&front.imprint),
            back.map_or(String::new(), |l| pill_match::imprint_key(&l.imprint)),
        ];
        for k in raw {
            if !k.is_empty() && !keys.contains(&k) {
                keys.push(k);
            }
        }
        let found = repo.imprint_candidates(&keys);
        (rank_candidates(found, &f, b.as_ref()), false)
    } else {
        let looks: Vec<&PillLook> = match back {
            Some(back) => vec![front, back],
            None => vec![front],
        };
        let shape = looks
            .iter()
            .find(|lk| !lk.shape.is_empty())
            .map_or("", |lk| lk.shape.as_str());
        let form = looks
            .iter()
            .find(|lk| !lk.form.is_empty())
            .map_or("", |lk| lk.form.as_str());
        // 캡슐이면 타원형·장방형을 함께 본다 (호출하는 쪽이 넓혀서 준다).
        let mut shapes: Vec<String> = pill_match::shape_group(shape, form).into_iter().collect();
        shapes.sort();
        let mut colors: Vec<String> = looks
            .iter()
            .flat_map(|lk| pill_match::color_set(&lk.color))
            .collect::<HashSet<String>>()
            .into_iter()
            .collect();
        colors.sort();
        // 모양도 색도 못 읽었으면 찾을 기준이 없다
        let found = if shapes.is_empty() && colors.is_empty() {
            Vec::new()
        } else {
            repo.look_candidates(&shapes, &colors, LOOK_LIMIT)
        };
        (rank_candidates(found, &f, b.as_ref()), true)
    }
}

/// 응답을 만든다. SQL 경로는 비동기로 가져온 값으로 이 함수를 쓴다.
#[allow(clippy::too_many_arguments)]
pub fn build_response(
    front: PillLook,
    back: Option<PillLook>,
    candidates: Vec<PillCandidate>,
    no_imprint: bool,
    total_count: i64,
    last_refresh: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    can_refresh: bool,
) -> PillIdentifyResponse {
    let days = last_refresh.map(|last| (now - last).num_milliseconds() as f64 / 86_400_000.0);
    let top = candidates.first().map(|c| c.score);
    // 각인을 못 읽은 사진은 `needs_refresh`가 자료가 없을 때만 참이다.
    let refreshing = can_refresh && pill_match::needs_refresh(top, days, !no_imprint);
    PillIdentifyResponse {
        disclaimer: default_disclaimer(),
        front,
        back,
        candidates,
        no_imprint,
        refreshing,
        empty_data: total_count == 0,
    }
}

/// 사진을 읽고 후보를 찾는다. refreshing이면 부른 쪽(라우터)이 뒤에서 전체를 다시 받는다.
pub async fn identify_pill<R: PillPhotoRepo>(
    vision: &Vision,
    repo: &R,
    front_image: &[u8],
    back_image: Option<&[u8]>,
    now: DateTime<Utc>,
    can_refresh: bool,
) -> Result<PillIdentifyResponse, AppError> {
    let front = vision.read_pill(front_image).await?;
    let back = match back_image {
        Some(image) => Some(vision.read_pill(image).await?),
        None => None,
    };
    let (candidates, no_imprint) = find_candidates(repo, &front, back.as_ref());
    Ok(build_response(
        front,
        back,
        candidates,
        no_imprint,
        repo.stored_count(),
        repo.refreshed_at(),
        now,
        can_refresh,
    ))
}

/// 낱알식별 정보를 전체로 받아 품목일련번호로 겹치지 않게 저장한다 (멈추면 start_page로 이어서). 저장한 건수.
pub async fn refresh_all<C: PillIdFetch + Sync, R: PillPhotoStore + Sync>(
    client: &C,
    repo: &R,
    rows: i64,
    start_page: i64,
) -> Result<i64, AppError> {
    let (total, first) = client.fetch_pill_page(start_page, rows).await?;
    let mut saved = repo.store_many(first).await?;
    // 전체 쪽수 (Python `math.ceil(total / rows)`와 같다).
    let pages = if total > 0 && rows > 0 {
        (total + rows - 1) / rows
    } else {
        0
    };
    for page in (start_page + 1)..=pages {
        let (_, pills) = client.fetch_pill_page(page, rows).await?;
        saved += repo.store_many(pills).await?;
        tracing::info!("낱알식별 정보 받는 중: {page}/{pages}쪽 ({saved}건)");
    }
    repo.mark_refreshed(total).await?;
    tracing::info!("낱알식별 정보 전체 받기 끝: {saved}건 (식약처 전체 {total}건)");
    Ok(saved)
}

/// 전체 받기를 뒤에서 실행한다.
/// 라우터가 지금 결과는 바로 주고, 이 손잡이로 뒷일을 본다.
/// 범위는 `refresh_all` 그대로다: `start_page`부터 끝쪽까지 전 페이지, `PAGE_ROWS`씩.
pub fn spawn_refresh_all<C, R>(
    client: C,
    repo: R,
    rows: i64,
    start_page: i64,
) -> tokio::task::JoinHandle<Result<i64, AppError>>
where
    C: PillIdFetch + Send + Sync + 'static,
    R: PillPhotoStore + Send + Sync + 'static,
{
    tokio::spawn(async move { refresh_all(&client, &repo, rows, start_page).await })
}
