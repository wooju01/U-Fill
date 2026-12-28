//! 무차별 대입·대량 쓰기 방지용 인메모리 속도 제한. Python `core/rate_limit.py`와 같다.
//!
//! 분당 IP당 허용 횟수 (signup·login·logout 30, import 10).
//! 단일 프로세스용이며, 여러 대로 늘리면 공유 저장소로 옮긴다.
//! `AppState`마다 따로 두어 테스트를 격리한다 (Python은 모듈 전역).

use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
    time::Instant,
};

use crate::errors::AppError;

/// 끝점별 분당 허용 횟수.
fn limit_for(endpoint: &str) -> Option<u32> {
    match endpoint {
        "signup" | "login" | "logout" => Some(30),
        "import" => Some(10),
        _ => None,
    }
}

/// 키(IP+엔드포인트)별 최근 요청 시각.
#[derive(Debug, Default)]
pub struct RateLimiter {
    attempts: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 요청을 기록한다. 윈도우 안 요청이 한도를 넘으면 429 오류다.
    pub fn check(&self, endpoint: &str, ip: &str) -> Result<(), AppError> {
        let Some(limit) = limit_for(endpoint) else {
            return Ok(());
        };
        let key = format!("{endpoint}:{ip}");
        let now = Instant::now();
        let mut all = self.attempts.lock().expect("잠금 오류");
        let queue = all.entry(key).or_default();
        while queue
            .front()
            .is_some_and(|t| now.duration_since(*t).as_secs() >= 60)
        {
            queue.pop_front();
        }
        if queue.len() >= limit as usize {
            return Err(AppError::too_many_requests());
        }
        queue.push_back(now);
        if all.len() > 10_000 {
            let drop: Vec<String> = all.keys().take(1_000).cloned().collect();
            for k in drop {
                all.remove(&k);
            }
        }
        Ok(())
    }
}

/// 요청 IP. TCP 정보가 없으면(테스트) `"unknown"`이다 (Python `request.client.host or "unknown"`과 동일).
pub struct Ip(pub String);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for Ip {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        use axum::extract::ConnectInfo;
        let ip = parts
            .extensions
            .get::<ConnectInfo<std::net::SocketAddr>>()
            .map(|c| c.0.ip().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        Ok(Self(ip))
    }
}
