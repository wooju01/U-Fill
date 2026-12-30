//! 사진 파이프라인 동시 처리 상한. Python에는 없는 Rust 단독 보호 장치다.
//!
//! 배경: 사진 50동시에서 DB풀(5) 포화 + tokio I/O 드라이버 패닉(OS 1450)으로
//! 프로세스가 죽었다 (`docs/tech/flood-local-extreme.md` §3). 사진 5개 입구
//! (`/chat/photo`·`/ocr/envelope`·`/ocr/envelope/stream`·`/pills/look`·`/pills/imprint`)가
//! 이 문을 함께 지나가며, decode~OCR~비전~저장 전 구간을 한 permit으로 덮는다.
//!
//! - 실행 상한: `PHOTO_MAX_CONCURRENT` (기본 4, DB풀 5보다 작게).
//! - 대기 상한: 실행+대기 합이 `permits + PHOTO_QUEUE_MAX`(기본 32)를 넘으면 즉시 429.
//! - 대기 시간: `PHOTO_QUEUE_TIMEOUT_SECONDS`(기본 60초)를 넘으면 429.
//! - 반납: `PhotoPermit`이 Drop되면 tokio가 자리를 돌려준다. 성공·실패·`?` 조기 반환·
//!   패닉·태스크 취소(클라이언트 연결 끊김) 어느 경로에서도 반납된다.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::sync::{Semaphore, SemaphorePermit};

use crate::errors::AppError;

/// 사진 동시 처리 문. `AppState`마다 하나씩 두어 테스트를 격리한다.
#[derive(Debug)]
pub struct PhotoGate {
    sem: Semaphore,
    /// 문 안에 있는 수 (실행 중 + 대기 중). 자리(`PhotoPermit`)를 떨굴 때 빠진다.
    inflight: AtomicUsize,
    /// `permits + queue_max`. 이 수를 넘게 들어오면 즉시 거절한다.
    cap: usize,
    /// 자리 기다림 한도. 넘으면 거절한다.
    wait_timeout: Duration,
}

impl PhotoGate {
    /// `permits` 실행 상한(최소 1), `queue_max` 대기 상한, `wait_timeout` 대기 한도.
    pub fn new(permits: usize, queue_max: usize, wait_timeout: Duration) -> Self {
        let permits = permits.max(1);
        Self {
            sem: Semaphore::new(permits),
            inflight: AtomicUsize::new(0),
            cap: permits + queue_max,
            wait_timeout,
        }
    }

    /// 설정값으로 만든다.
    pub fn from_settings(settings: &crate::config::Settings) -> Self {
        Self::new(
            settings.photo_max_concurrent,
            settings.photo_queue_max,
            Duration::from_secs(settings.photo_queue_timeout_seconds),
        )
    }

    /// 빈 자리 하나를 잡는다. 줄이 꽉 찼거나 오래 기다리면 429다.
    /// 돌려준 자리를 쥐고 있는 동안 파이프라인이 돈다. 떨구면 자리가 빈다.
    pub async fn enter(&self) -> Result<PhotoPermit<'_>, AppError> {
        // 먼저 센다: 세마포어 FIFO 줄 안에 들어간 뒤에는 셀 수 없어서.
        // 센 수는 자리를 떨굴 때까지 들고 있어, 상한은 정확히 '실행+대기' 합이다.
        let prev = self.inflight.fetch_add(1, Ordering::SeqCst);
        if prev >= self.cap {
            self.inflight.fetch_sub(1, Ordering::SeqCst);
            return Err(AppError::photo_busy());
        }
        let acquired = tokio::time::timeout(self.wait_timeout, self.sem.acquire()).await;
        match acquired {
            Ok(Ok(permit)) => Ok(PhotoPermit {
                _permit: permit,
                inflight: &self.inflight,
            }),
            // 타임아웃이거나(정상) 문이 닫혔거나(닫는 코드가 없으므로 올 수 없음).
            _ => {
                self.inflight.fetch_sub(1, Ordering::SeqCst);
                Err(AppError::photo_busy())
            }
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
}

/// 잡은 자리. 떨구면(`drop`) tokio 자리와 문 안 셈이 함께 돌아간다.
#[derive(Debug)]
pub struct PhotoPermit<'a> {
    _permit: SemaphorePermit<'a>,
    inflight: &'a AtomicUsize,
}

impl Drop for PhotoPermit<'_> {
    fn drop(&mut self) {
        self.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(permits: usize, queue_max: usize, timeout_ms: u64) -> PhotoGate {
        PhotoGate::new(permits, queue_max, Duration::from_millis(timeout_ms))
    }

    #[tokio::test]
    async fn takes_and_returns_permit() {
        let gate = gate(1, 8, 60_000);
        assert_eq!(gate.available(), 1);
        let permit = gate.enter().await.expect("빈 자리가 있어야 한다");
        assert_eq!(gate.available(), 0);
        assert_eq!(gate.inflight(), 1);
        drop(permit);
        assert_eq!(gate.available(), 1);
        assert_eq!(gate.inflight(), 0);
        let _again = gate.enter().await.expect("돌려준 자리를 다시 잡는다");
    }

    #[tokio::test]
    async fn queue_full_rejects_at_once() {
        // 실행 1 + 대기 1까지만 받고, 그 다음은 기다리지 않고 429다.
        let gate = std::sync::Arc::new(gate(1, 1, 60_000));
        let _first = gate.enter().await.expect("첫 자리는 잡힌다");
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
        drop(_first);
        assert!(second.await.expect("join"), "기다리던 둘째가 든다");
    }

    #[tokio::test]
    async fn wait_timeout_rejects() {
        let gate = gate(1, 8, 20);
        let _first = gate.enter().await.expect("첫 자리는 잡힌다");
        let start = std::time::Instant::now();
        let err = gate.enter().await.expect_err("20ms 기다리고 거절이다");
        assert_eq!(err.status, 429);
        assert!(start.elapsed() < Duration::from_secs(5), "한도 안에 돌아온다");
        assert_eq!(err.code, "PHOTO_BUSY");
        assert_eq!(gate.inflight(), 1, "시간 다 된 건 빠진다");
    }

    #[tokio::test]
    async fn permit_returns_on_task_abort() {
        // 클라이언트가 끊으면 핸들러 태스크가 취소된다. 자리도 함께 돌아와야 한다.
        let gate = std::sync::Arc::new(gate(1, 8, 60_000));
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
}
