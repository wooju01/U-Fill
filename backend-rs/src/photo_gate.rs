//! 사진 파이프라인 동시 처리 상한. Python에는 없는 Rust 단독 보호 장치다.
//!
//! 배경: 사진 50동시에서 DB풀(5) 포화 + tokio I/O 드라이버 패닉(OS 1450)으로
//! 프로세스가 죽었다 (`docs/tech/flood-local-extreme.md` §3). 사진 5개 입구
//! (`/chat/photo`·`/ocr/envelope`·`/ocr/envelope/stream`·`/pills/look`·`/pills/imprint`)가
//! 이 문을 함께 지나가며, decode~OCR~비전~저장 전 구간을 한 permit으로 덮는다.
//!
//! 상한은 고정값이 아니라 적응형이다 (AIMD): 처리 지연이 기준선 근처면 천천히
//! 올리고(+1), 기준선의 2배를 넘거나 오류가 나면 절반으로 내린다. 같은 구간에서
//! 오류가 두 번이면 그 상한은 벽으로 배워 다시 안 올라간다 (풀 고갈 같은 절벽형
//! 한계에서 진동하지 않게). 범위는 `PHOTO_MIN_CONCURRENT`~`PHOTO_MAX_CONCURRENT`
//! (기본 1~8), 시작은 `PHOTO_INITIAL_CONCURRENT`(기본 4).
//! `PHOTO_ADAPTIVE=false`면 초기값에 고정된다.
//! 대기 줄 상한(`PHOTO_QUEUE_MAX`, 기본 32)·대기 한도(`PHOTO_QUEUE_TIMEOUT_SECONDS`,
//! 기본 60초)를 넘으면 429 `PHOTO_BUSY`다.
//!
//! - 반납: `PhotoPermit`이 Drop되면 tokio가 자리를 돌려준다. 성공·실패·`?` 조기 반환·
//!   패닉·태스크 취소(클라이언트 연결 끊김) 어느 경로에서도 반납된다.
//! - 지연 표본: `complete`가 잰다. 빼먹고 떨구면(패닉·취소) 오류로 친다.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::{Semaphore, SemaphorePermit};

use crate::errors::AppError;

/// 기준선 EWMA 가중 (느림). 급등을 따라가 버리면 내리는 쪽이 안 걸리므로,
/// 5배 급등이 3표본째에 걸리게 0.05로 둔다.
const ALPHA_SLOW: f64 = 0.05;
/// 최근 지연 EWMA 가중. 한 번 튄 표본만으로는 내리는 쪽에 안 걸리게 0.25로 둔다.
const ALPHA_FAST: f64 = 0.25;
/// 조절 한 번에 필요한 최소 표본 수. 단일 표본에는 반응하지 않는다.
const MIN_SAMPLES: u64 = 4;
/// 조절 간격. 이 안에 한 번만 바꾼다.
const COOLDOWN: Duration = Duration::from_secs(5);
/// `최근 < 기준선 × UP_RATIO`면 +1.
const UP_RATIO: f64 = 1.2;
/// `최근 > 기준선 × DOWN_RATIO`면 절반.
const DOWN_RATIO: f64 = 2.0;
/// 비교 기준선 하한. 1ms 밑(테스트 mock 속도)에서는 내리지 않는다.
const MIN_BASELINE_MS: f64 = 1.0;

/// 문 설정. `from_settings`가 환경 변수에서 읽는다.
#[derive(Debug, Clone)]
pub struct PhotoGateConfig {
    /// 시작 상한.
    pub initial: usize,
    /// 적응 하한.
    pub min_limit: usize,
    /// 적응 상한.
    pub max_limit: usize,
    /// 대기 줄 상한 (실행+대기 합 기준).
    pub queue_max: usize,
    /// 자리 기다림 한도.
    pub wait_timeout: Duration,
    /// 거짓이면 초기값에 고정 (킬 스위치).
    pub adaptive: bool,
}

/// 코어 수로 시작 상한을 계산한다. 사진 1건이 디코딩·리사이즈로 코어 하나를
/// 잠깐 쓰므로 4코어당 1와이드로 잡는다. DB풀 5는 사진 경로에서 병목이 아님을
/// 측정으로 확인해서 계산에 넣지 않는다.
pub fn computed_initial(cores: usize) -> usize {
    (cores / 4).clamp(1, 8)
}

impl PhotoGateConfig {
    /// 설정값으로 만든다. 어긋난 값은 평탄화한다 (최소 1, 최소≤시작≤최대).
    /// 시작 상한을 직접 적지 않았으면 코어 수로 계산한다.
    pub fn from_settings(settings: &crate::config::Settings) -> Self {
        let min_limit = settings.photo_min_concurrent.max(1);
        let max_limit = settings.photo_max_concurrent.max(min_limit);
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let computed = computed_initial(cores);
        let initial = match settings.photo_initial_concurrent {
            None => {
                let initial = computed.clamp(min_limit, max_limit);
                tracing::info!(
                    "사진 초기 상한 계산: 코어 {cores} ÷ 4 = {computed} (최종 {initial})"
                );
                initial
            }
            Some(explicit) => {
                let initial = explicit.clamp(min_limit, max_limit);
                tracing::info!(
                    "사진 초기 상한 직접 지정: {initial} (계산값 {computed} 무시, 코어 {cores})"
                );
                initial
            }
        };
        Self {
            initial,
            min_limit,
            max_limit,
            queue_max: settings.photo_queue_max,
            wait_timeout: Duration::from_secs(settings.photo_queue_timeout_seconds),
            adaptive: settings.photo_adaptive,
        }
    }
}

/// 적응 상태. `complete`·`Drop`에서 잠깐 잡는다 (대기 없음).
#[derive(Debug)]
struct AdaptState {
    /// 느린 EWMA (ms). 비교 기준.
    baseline_ms: f64,
    /// 빠른 EWMA (ms). 최근 지연.
    recent_ms: f64,
    /// 기준선이 첫 성공 표본으로 잡혔는지.
    seeded: bool,
    /// 받은 완료 수 (성공+오류).
    events: u64,
    /// 마지막 조절 뒤 완료 수.
    since_adjust: u64,
    /// 마지막 조절 뒤 오류 수. 2개 이상이면 실패 상한을 배운다.
    errors_since_adjust: u64,
    /// 오류로 내린 적 있는 가장 낮은 상한. 올리기는 이 값 밑으로만 한다.
    failed_at: u64,
    /// 마지막 조절 시각. 없으면(첫 조절) 쿨다운을 안 본다.
    last_adjust: Option<Instant>,
}

impl AdaptState {
    fn new() -> Self {
        Self {
            baseline_ms: 0.0,
            recent_ms: 0.0,
            seeded: false,
            events: 0,
            since_adjust: 0,
            errors_since_adjust: 0,
            failed_at: u64::MAX,
            last_adjust: None,
        }
    }
}

/// 사진 동시 처리 문. `AppState`마다 하나씩 두어 테스트를 격리한다.
#[derive(Debug)]
pub struct PhotoGate {
    sem: Semaphore,
    /// 지금 상한 (적응 목표). 세마포어 자릿수는 뒤따라 맞춘다.
    target: AtomicUsize,
    /// 문 안에 있는 수 (실행 중 + 대기 중). 자리(`PhotoPermit`)를 떨굴 때 빠진다.
    inflight: AtomicUsize,
    config: PhotoGateConfig,
    adapt: Mutex<AdaptState>,
}

impl PhotoGate {
    /// 설정값으로 만든다.
    pub fn from_settings(settings: &crate::config::Settings) -> Self {
        Self::new(PhotoGateConfig::from_settings(settings))
    }

    /// 설정 그대로 만든다.
    pub fn new(config: PhotoGateConfig) -> Self {
        Self {
            sem: Semaphore::new(config.initial.max(1)),
            target: AtomicUsize::new(config.initial.max(1)),
            inflight: AtomicUsize::new(0),
            config,
            adapt: Mutex::new(AdaptState::new()),
        }
    }

    /// 빈 자리 하나를 잡는다. 줄이 꽉 찼거나 오래 기다리면 429다.
    /// 돌려준 자리로 `complete`를 불러 지연 표본을 남긴다. 떨구면 자리가 빈다.
    pub async fn enter(&self) -> Result<PhotoPermit<'_>, AppError> {
        // 먼저 센다: 세마포어 FIFO 줄 안에 들어간 뒤에는 셀 수 없어서.
        // 센 수는 자리를 떨굴 때까지 들고 있어, 상한은 정확히 '실행+대기' 합이다.
        let cap = self.target.load(Ordering::SeqCst) + self.config.queue_max;
        let prev = self.inflight.fetch_add(1, Ordering::SeqCst);
        if prev >= cap {
            self.inflight.fetch_sub(1, Ordering::SeqCst);
            return Err(AppError::photo_busy());
        }
        let acquired = tokio::time::timeout(self.config.wait_timeout, self.sem.acquire()).await;
        match acquired {
            Ok(Ok(permit)) => Ok(PhotoPermit {
                permit: Some(permit),
                start: Instant::now(),
                completed: false,
                gate: self,
            }),
            // 타임아웃이거나(정상) 문이 닫혔거나(닫는 코드가 없으므로 올 수 없음).
            _ => {
                self.inflight.fetch_sub(1, Ordering::SeqCst);
                Err(AppError::photo_busy())
            }
        }
    }

    /// 처리 하나가 끝났다. 지연 표본을 남기고 필요하면 상한을 바꾼다.
    /// 오류는 기준선(EWMA)에 넣지 않지만 셈에는 넣어, 오류만 몰려도 내린다.
    fn record(&self, elapsed_ms: f64, is_error: bool) {
        let mut adapt = self.adapt.lock().expect("잠금 오류");
        if !is_error {
            if !adapt.seeded {
                adapt.baseline_ms = elapsed_ms;
                adapt.recent_ms = elapsed_ms;
                adapt.seeded = true;
            } else {
                adapt.baseline_ms += ALPHA_SLOW * (elapsed_ms - adapt.baseline_ms);
                adapt.recent_ms += ALPHA_FAST * (elapsed_ms - adapt.recent_ms);
            }
        }
        adapt.events += 1;
        adapt.since_adjust += 1;
        if is_error {
            adapt.errors_since_adjust += 1;
        }
        if !self.config.adaptive {
            return;
        }
        if adapt.events < MIN_SAMPLES || adapt.since_adjust < MIN_SAMPLES {
            return;
        }
        if adapt.last_adjust.is_some_and(|at| at.elapsed() < COOLDOWN) {
            return;
        }
        let base = adapt.baseline_ms.max(MIN_BASELINE_MS);
        let target = self.target.load(Ordering::SeqCst);
        let (next, why) = if is_error {
            // 같은 구간에서 오류가 두 번이면 이 상한은 벽이다. 다시 안 올라간다.
            if adapt.errors_since_adjust >= 2 {
                adapt.failed_at = adapt.failed_at.min(target as u64);
            }
            (target.saturating_div(2).max(self.config.min_limit), "오류")
        } else if adapt.recent_ms > base * DOWN_RATIO {
            (
                target.saturating_div(2).max(self.config.min_limit),
                "지연 급증",
            )
        } else if adapt.recent_ms < base * UP_RATIO {
            // 배운 상한 밑으로만 올린다.
            let up_cap = (self.config.max_limit as u64)
                .min(adapt.failed_at.saturating_sub(1).max(1)) as usize;
            ((target + 1).min(up_cap), "지연 안정")
        } else {
            return;
        };
        if next == target {
            return;
        }
        adapt.since_adjust = 0;
        adapt.errors_since_adjust = 0;
        adapt.last_adjust = Some(Instant::now());
        self.target.store(next, Ordering::SeqCst);
        if next > target {
            self.sem.add_permits(next - target);
        }
        // 줄이기는 떨굴 때 맞춘다 (`reconcile`). 자리가 돌아올 때마다 남는 자리를 지운다.
        tracing::info!(
            "사진 동시 상한 변경 {target}→{next} (근거: {why}, 기준선 {base:.0}ms, 최근 {:.0}ms, 오류 {is_error})",
            adapt.recent_ms,
        );
    }

    /// 세마포어 자릿수를 목표에 맞춘다. 남는 자리는 그때그때 지운다.
    fn reconcile(&self) {
        let target = self.target.load(Ordering::SeqCst);
        while self.sem.available_permits() > target {
            let Ok(permit) = self.sem.try_acquire() else {
                break;
            };
            permit.forget();
        }
    }

    /// 지금 빈 자리 수 (관측·테스트용).
    pub fn available(&self) -> usize {
        self.sem.available_permits()
    }

    /// 문 안에 있는 수, 실행 중 + 대기 중 (관측·테스트용).
    pub fn inflight(&self) -> usize {
        self.inflight.load(Ordering::SeqCst)
    }

    /// 지금 상한 (관측·테스트용).
    pub fn current_limit(&self) -> usize {
        self.target.load(Ordering::SeqCst)
    }
}

/// 잡은 자리. `complete`로 지연 표본을 남기고, 떨구면(`drop`) 자리가 돌아간다.
/// `complete` 없이 떨구면(패닉·취소) 오류로 친다.
#[derive(Debug)]
pub struct PhotoPermit<'a> {
    permit: Option<SemaphorePermit<'a>>,
    start: Instant,
    completed: bool,
    gate: &'a PhotoGate,
}

impl PhotoPermit<'_> {
    /// 처리가 끝났다. 자리를 돌려주기 전에 지연 표본을 남긴다.
    pub fn complete(self, is_error: bool) {
        let elapsed_ms = self.start.elapsed().as_secs_f64() * 1000.0;
        self.finish(Some((elapsed_ms, is_error)));
    }

    /// 응답 상태로 표본을 남긴다 (Python 미들웨어와 같음).
    /// 5xx는 오류, 4xx(클라이언트 잘못)는 표본 없이 놓고, 그 밖은 성공 표본이다.
    pub fn complete_status(self, status: u16) {
        let elapsed_ms = self.start.elapsed().as_secs_f64() * 1000.0;
        if status >= 500 {
            self.finish(Some((elapsed_ms, true)));
        } else if status >= 400 {
            self.finish(None);
        } else {
            self.finish(Some((elapsed_ms, false)));
        }
    }

    /// 자리를 돌려준다. 표본이 없으면(`None`) 셈에도 넣지 않는다.
    fn finish(mut self, sample: Option<(f64, bool)>) {
        self.completed = true;
        if let Some((elapsed_ms, is_error)) = sample {
            self.gate.record(elapsed_ms, is_error);
        }
        self.gate.reconcile();
        drop(self.permit.take());
        self.gate.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Drop for PhotoPermit<'_> {
    fn drop(&mut self) {
        if !self.completed {
            self.completed = true;
            self.gate.record(0.0, true);
            self.gate.reconcile();
            drop(self.permit.take());
            self.gate.inflight.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(permits: usize, queue_max: usize, timeout_ms: u64) -> PhotoGate {
        PhotoGate::new(PhotoGateConfig {
            initial: permits,
            min_limit: 1,
            max_limit: permits,
            queue_max,
            wait_timeout: Duration::from_millis(timeout_ms),
            adaptive: false,
        })
    }

    fn adaptive(initial: usize, min_limit: usize, max_limit: usize) -> PhotoGate {
        PhotoGate::new(PhotoGateConfig {
            initial,
            min_limit,
            max_limit,
            queue_max: 32,
            wait_timeout: Duration::from_secs(60),
            adaptive: true,
        })
    }

    /// 표본을 직접 넣는다. `complete`의 시간 재기를 타지 않아 확정적이다.
    fn feed(gate: &PhotoGate, ms: f64, is_error: bool) {
        gate.record(ms, is_error);
        gate.reconcile();
    }

    #[test]
    fn computed_initial_follows_cores() {
        // 4코어당 1와이드, 1~8로 자른다.
        assert_eq!(computed_initial(1), 1);
        assert_eq!(computed_initial(4), 1);
        assert_eq!(computed_initial(8), 2);
        assert_eq!(computed_initial(16), 4);
        assert_eq!(computed_initial(32), 8);
        assert_eq!(computed_initial(64), 8);
    }

    #[tokio::test]
    async fn takes_and_returns_permit() {
        let gate = fixed(1, 8, 60_000);
        assert_eq!(gate.available(), 1);
        let permit = gate.enter().await.expect("빈 자리가 있어야 한다");
        assert_eq!(gate.available(), 0);
        assert_eq!(gate.inflight(), 1);
        permit.complete(false);
        assert_eq!(gate.available(), 1);
        assert_eq!(gate.inflight(), 0);
        let _again = gate.enter().await.expect("돌려준 자리를 다시 잡는다");
    }

    #[tokio::test]
    async fn queue_full_rejects_at_once() {
        // 실행 1 + 대기 1까지만 받고, 그 다음은 기다리지 않고 429다.
        let gate = std::sync::Arc::new(fixed(1, 1, 60_000));
        let first = gate.enter().await.expect("첫 자리는 잡힌다");
        let second = tokio::spawn({
            let gate = gate.clone();
            // 자리 자체는 태스크 밖으로 못 내보낸다(빌림). 들었는지만 본다.
            async move { gate.enter().await.is_ok() }
        });
        // 둘이 문 안에 들었는지 센다 (잠자기 맞추기 없이 확정적으로).
        let start = std::time::Instant::now();
        while gate.inflight() < 2 && start.elapsed() < Duration::from_secs(5) {
            tokio::task::yield_now().await;
        }
        assert_eq!(gate.inflight(), 2, "둘째가 줄을 잡고 있어야 한다");
        let start = std::time::Instant::now();
        let rejected = gate.enter().await;
        assert!(rejected.is_err(), "셋째는 즉시 거절이다");
        assert_eq!(rejected.unwrap_err().status, 429);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "기다리지 않고 돌아온다"
        );
        assert_eq!(gate.inflight(), 2, "거절된 셋째는 세지 않는다");
        first.complete(false);
        assert!(second.await.expect("join"), "기다리던 둘째가 든다");
    }

    #[tokio::test]
    async fn wait_timeout_rejects() {
        let gate = fixed(1, 8, 20);
        let first = gate.enter().await.expect("첫 자리는 잡힌다");
        let start = std::time::Instant::now();
        let err = gate.enter().await.expect_err("20ms 기다리고 거절이다");
        assert_eq!(err.status, 429);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "한도 안에 돌아온다"
        );
        assert_eq!(err.code, "PHOTO_BUSY");
        assert_eq!(gate.inflight(), 1, "시간 다 된 건 빠진다");
        first.complete(false);
    }

    #[tokio::test]
    async fn permit_returns_on_task_abort() {
        // 클라이언트가 끊으면 핸들러 태스크가 취소된다. 자리도 함께 돌아와야 한다.
        let gate = std::sync::Arc::new(fixed(1, 8, 60_000));
        let held = tokio::spawn({
            let gate = gate.clone();
            async move {
                let _permit = gate.enter().await.expect("자리를 잡는다");
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
        let start = std::time::Instant::now();
        while gate.available() != 0 && start.elapsed() < Duration::from_secs(5) {
            tokio::task::yield_now().await;
        }
        assert_eq!(gate.available(), 0, "자리를 쥐고 있어야 한다");
        held.abort();
        let _ = held.await;
        assert_eq!(gate.available(), 1, "취소해도 자리가 돌아온다");
        assert_eq!(gate.inflight(), 0, "셈도 함께 돌아온다");
        let _again = gate.enter().await.expect("돌아온 자리를 잡는다");
    }

    #[test]
    fn rises_slowly_on_stable_latency() {
        let gate = adaptive(2, 1, 8);
        for _ in 0..MIN_SAMPLES {
            feed(&gate, 100.0, false);
        }
        assert_eq!(gate.current_limit(), 3, "안정 지연에 +1");
        assert_eq!(gate.available(), 3, "자릿수도 함께 는다");
    }

    #[test]
    fn single_sample_does_not_move() {
        let gate = adaptive(4, 1, 8);
        for _ in 0..MIN_SAMPLES - 1 {
            feed(&gate, 100.0, false);
        }
        assert_eq!(gate.current_limit(), 4, "최소 표본 전에는 그대로");
        feed(&gate, 100.0, false);
        assert_eq!(gate.current_limit(), 5, "최소 표본이 차면 오른다");
    }

    #[test]
    fn halves_on_latency_spike() {
        let gate = adaptive(4, 1, 8);
        for _ in 0..8 {
            feed(&gate, 100.0, false);
        }
        let grown = gate.current_limit();
        assert!(grown > 4, "기준선이 잡히고 오른다");
        // 쿨다운을 피하려고 잠그고 지운다 (테스트 전용).
        {
            let mut adapt = gate.adapt.lock().expect("잠금 오류");
            adapt.last_adjust = None;
            adapt.since_adjust = MIN_SAMPLES;
        }
        for _ in 0..MIN_SAMPLES {
            feed(&gate, 500.0, false);
        }
        assert!(
            gate.current_limit() < grown,
            "기준선 2배 초과에 절반으로 내린다"
        );
    }

    #[test]
    fn halves_on_error() {
        let gate = adaptive(4, 1, 8);
        for _ in 0..MIN_SAMPLES {
            feed(&gate, 100.0, false);
        }
        assert_eq!(gate.current_limit(), 5);
        {
            let mut adapt = gate.adapt.lock().expect("잠금 오류");
            adapt.last_adjust = None;
            adapt.since_adjust = MIN_SAMPLES;
        }
        feed(&gate, 0.0, true);
        assert_eq!(gate.current_limit(), 2, "오류에 절반으로 내린다");
    }

    #[test]
    fn errors_learn_ceiling() {
        // 같은 구간 오류 두 번이면 그 상한은 벽이다. 밑으로만 다시 올린다.
        let gate = adaptive(4, 1, 8);
        for _ in 0..MIN_SAMPLES {
            feed(&gate, 0.0, true);
        }
        assert_eq!(gate.current_limit(), 2, "오류에 절반으로 내린다");
        for _ in 0..3 {
            {
                let mut adapt = gate.adapt.lock().expect("잠금 오류");
                adapt.last_adjust = None;
                adapt.since_adjust = MIN_SAMPLES;
            }
            for _ in 0..MIN_SAMPLES {
                feed(&gate, 100.0, false);
            }
        }
        assert_eq!(gate.current_limit(), 3, "배운 벽(4) 밑으로만 올린다");
    }

    #[test]
    fn single_error_learns_no_ceiling() {
        // 오류 한 번은 내리기만 하고 벽으로 안 배운다. 다시 위로 회복된다.
        let gate = adaptive(4, 1, 8);
        for _ in 0..MIN_SAMPLES {
            feed(&gate, 100.0, false);
        }
        assert_eq!(gate.current_limit(), 5);
        {
            let mut adapt = gate.adapt.lock().expect("잠금 오류");
            adapt.last_adjust = None;
            adapt.since_adjust = MIN_SAMPLES;
        }
        feed(&gate, 0.0, true);
        assert_eq!(gate.current_limit(), 2);
        for _ in 0..3 {
            {
                let mut adapt = gate.adapt.lock().expect("잠금 오류");
                adapt.last_adjust = None;
                adapt.since_adjust = MIN_SAMPLES;
            }
            for _ in 0..MIN_SAMPLES {
                feed(&gate, 100.0, false);
            }
        }
        assert_eq!(gate.current_limit(), 5, "벽을 안 배웠으니 원래대로 올린다");
    }

    #[test]
    fn errors_alone_can_halve() {
        // 성공 없이 오류만 몰려도 최소 표본이 차면 내린다.
        let gate = adaptive(4, 1, 8);
        for _ in 0..MIN_SAMPLES - 1 {
            feed(&gate, 0.0, true);
        }
        assert_eq!(gate.current_limit(), 4, "최소 표본 전에는 그대로");
        feed(&gate, 0.0, true);
        assert_eq!(gate.current_limit(), 2, "오류 4개에 절반으로 내린다");
    }

    #[test]
    fn stays_within_range() {
        let gate = adaptive(4, 1, 8);
        for _ in 0..40 {
            {
                let mut adapt = gate.adapt.lock().expect("잠금 오류");
                adapt.last_adjust = None;
                adapt.since_adjust = MIN_SAMPLES;
            }
            feed(&gate, 100.0, false);
        }
        assert_eq!(gate.current_limit(), 8, "최대를 넘지 않는다");
        for _ in 0..40 {
            {
                let mut adapt = gate.adapt.lock().expect("잠금 오류");
                adapt.last_adjust = None;
                adapt.since_adjust = MIN_SAMPLES;
            }
            feed(&gate, 0.0, true);
        }
        assert_eq!(gate.current_limit(), 1, "최소 밑으로 안 내려간다");
    }

    #[test]
    fn fixed_mode_does_not_move() {
        let gate = fixed(4, 32, 60_000);
        for _ in 0..20 {
            feed(&gate, 100.0, false);
        }
        feed(&gate, 0.0, true);
        for _ in 0..20 {
            feed(&gate, 10_000.0, false);
        }
        assert_eq!(gate.current_limit(), 4, "고정 모드에서는 안 움직인다");
    }

    #[test]
    fn cooldown_suppresses_rapid_adjusts() {
        let gate = adaptive(2, 1, 8);
        for _ in 0..MIN_SAMPLES {
            feed(&gate, 100.0, false);
        }
        assert_eq!(gate.current_limit(), 3);
        // 쿨다운 안에 표본을 더 넣어도 두 번째 조절은 막힌다.
        for _ in 0..MIN_SAMPLES {
            feed(&gate, 100.0, false);
        }
        assert_eq!(gate.current_limit(), 3, "쿨다운 안에는 그대로");
    }

    /// 조절을 막는 조건(쿨다운·표본 수)을 푼다. 다음 `complete_status`가 바로 조절한다.
    fn ready(gate: &PhotoGate) {
        let mut adapt = gate.adapt.lock().expect("잠금 오류");
        adapt.last_adjust = None;
        adapt.since_adjust = MIN_SAMPLES + 8;
        adapt.events = adapt.events.max(MIN_SAMPLES + 8);
    }

    #[tokio::test]
    async fn status_mapping_matches_python() {
        // 2xx 성공 표본·5xx 오류·4xx 표본 제외 (Python 미들웨어와 같음).
        let gate = adaptive(4, 1, 8);
        for _ in 0..MIN_SAMPLES {
            gate.enter().await.expect("자리").complete_status(200);
        }
        assert_eq!(gate.current_limit(), 5, "성공에 오른다");
        // 4xx 연타: 셈에도 안 넣는다. 바로 조절할 상태에서도 안 움직인다.
        ready(&gate);
        for _ in 0..8 {
            gate.enter().await.expect("자리").complete_status(422);
        }
        assert_eq!(gate.current_limit(), 5, "4xx 연타에 안 내려간다");
        assert_eq!(gate.inflight(), 0, "놓은 자리는 빠진다");
        // 같은 조건에서 5xx는 오류로 내린다.
        ready(&gate);
        gate.enter().await.expect("자리").complete_status(500);
        assert_eq!(gate.current_limit(), 2, "5xx에 절반으로 내린다");
    }
}
