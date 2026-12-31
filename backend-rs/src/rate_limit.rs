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

/// WS 연결 상한: 서버 전체 100 (인증 전 연결도 포함).
pub const WS_MAX_CONNECTIONS: u32 = 100;
/// WS 연결 상한: 인증 뒤 사용자당 5.
pub const WS_MAX_PER_USER: u32 = 5;
/// WS 메시지 크기 상한 1MB (텍스트·바이너리 합산 기준, 바이트).
pub const WS_MAX_MESSAGE_BYTES: usize = 1024 * 1024;

/// 키(IP+엔드포인트)별 최근 요청 시각.
#[derive(Debug, Default)]
pub struct RateLimiter {
    attempts: Mutex<HashMap<String, VecDeque<Instant>>>,
    /// 사용자별 진행 중 채팅 수 (동시 1건 제한).
    inflight: Mutex<HashMap<String, u32>>,
    /// WS 전체 연결 수 (인증 전 포함).
    ws_total: Mutex<u32>,
    /// WS 사용자별 연결 수 (인증 뒤).
    ws_per_user: Mutex<HashMap<String, u32>>,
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

    /// 사용자별 분당 횟수. `endpoint`는 `"chat"`처럼 고정 키다.
    /// HTTP·WS가 같은 키를 써서 합산된다.
    pub fn check_user(&self, endpoint: &str, user_id: &str, limit: u32) -> Result<(), AppError> {
        let key = format!("user:{endpoint}:{user_id}");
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
        Ok(())
    }

    /// 사용자별 동시 채팅 1건 제한. 이미 진행 중이면 429다.
    /// 돌려준 가드가 살아 있는 동안 자리가 찬 것으로 친다 (RAII).
    pub fn begin_chat(&self, user_id: &str) -> Result<ChatGuard<'_>, AppError> {
        let key = format!("chat:{user_id}");
        let mut busy = self.inflight.lock().expect("잠금 오류");
        if busy.get(&key).is_some_and(|&n| n > 0) {
            return Err(AppError::chat_busy());
        }
        busy.insert(key.clone(), 1);
        Ok(ChatGuard {
            inflight: &self.inflight,
            key,
        })
    }
}

/// WS 전체 연결 자리표. 연결이 끊기면(`Drop`) 자리가 비어 다시 받을 수 있다.
/// `Arc`를 들고 있어 소켓 future와 함께 옮겨도 된다.
#[derive(Debug, Clone)]
pub struct WsTotalGuard {
    limiter: std::sync::Arc<RateLimiter>,
}

impl Drop for WsTotalGuard {
    fn drop(&mut self) {
        let mut total = self.limiter.ws_total.lock().expect("잠금 오류");
        *total = total.saturating_sub(1);
    }
}

/// WS 사용자별 연결 자리표. 세션이 끝나면(`Drop`) 자리가 비어 다시 받을 수 있다.
#[derive(Debug, Clone)]
pub struct WsUserGuard {
    limiter: std::sync::Arc<RateLimiter>,
    key: String,
}

impl Drop for WsUserGuard {
    fn drop(&mut self) {
        let mut per_user = self.limiter.ws_per_user.lock().expect("잠금 오류");
        if let Some(n) = per_user.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                per_user.remove(&self.key);
            }
        }
    }
}

impl RateLimiter {
    /// WS 연결을 1자리 차지한다. 전체 상한(인증 전 포함)을 넘으면 429다.
    /// 돌려준 가드가 살아 있는 동안 자리가 찬 것으로 친다 (RAII).
    /// `Arc`로 감싸 소켓 future로 옮긴다 (`on_upgrade`는 `'static`을 요구한다).
    pub fn ws_enter(self: &std::sync::Arc<Self>) -> Result<WsTotalGuard, AppError> {
        let mut total = self.ws_total.lock().expect("잠금 오류");
        if *total >= WS_MAX_CONNECTIONS {
            return Err(AppError::too_many_requests());
        }
        *total += 1;
        Ok(WsTotalGuard {
            limiter: self.clone(),
        })
    }

    /// WS 인증 뒤 사용자별 연결을 1자리 차지한다. 사용자당 상한을 넘으면 429다.
    /// 돌려준 가드가 살아 있는 동안 자리가 찬 것으로 친다 (RAII).
    pub fn ws_join(self: &std::sync::Arc<Self>, user_id: &str) -> Result<WsUserGuard, AppError> {
        let key = format!("ws:{user_id}");
        let mut per_user = self.ws_per_user.lock().expect("잠금 오류");
        if per_user.get(&key).is_some_and(|&n| n >= WS_MAX_PER_USER) {
            return Err(AppError::too_many_requests());
        }
        per_user
            .entry(key.clone())
            .and_modify(|n| *n += 1)
            .or_insert(1);
        Ok(WsUserGuard {
            limiter: self.clone(),
            key,
        })
    }
}

/// 진행 중 채팅 자리표. 떨어지면(`Drop`) 자리가 비어서 다음 질문을 받는다.
#[derive(Debug)]
pub struct ChatGuard<'a> {
    inflight: &'a Mutex<HashMap<String, u32>>,
    key: String,
}

impl Drop for ChatGuard<'_> {
    fn drop(&mut self) {
        let mut busy = self.inflight.lock().expect("잠금 오류");
        if let Some(n) = busy.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                busy.remove(&self.key);
            }
        }
    }
}

/// 미들웨어가 뽑은 클라이언트 IP (프록시 뒤 주소를 고친 값).
#[derive(Debug, Clone)]
pub struct ClientIp(pub String);

/// 클라이언트 IP를 정한다. 신뢰 목록에 든 프록시 뒤에서 온 요청만
/// `X-Forwarded-For` 첫 값을 쓰고, 그 밖에는 TCP 연결 주소를 쓴다.
/// 둘 다 없으면 `None`이다 (추출기는 `"unknown"`으로 둔다).
/// Python `request.client.host or "unknown"`과 같은 취지다.
pub fn resolve_client_ip(
    peer: Option<std::net::SocketAddr>,
    forwarded_for: Option<&str>,
    trusted: &[String],
) -> Option<String> {
    let peer_ip = peer.map(|s| s.ip());
    if !trusted.is_empty()
        && let Some(peer_ip) = peer_ip
        && trusted.iter().any(|t| trust_match(t, &peer_ip))
        && let Some(first) = forwarded_for
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        // 위조 방지는 위 `trust_match`가 맡는다. 값이 IP가 아니면 TCP 주소를 쓴다.
        if first.parse::<std::net::IpAddr>().is_ok() {
            return Some(first.to_string());
        }
    }
    peer_ip.map(|ip| ip.to_string())
}

/// 신뢰 목록 한 줄과 대조한다. `1.2.3.4`처럼 똑같거나 `10.0.0.0/8` 안에 들면 참이다.
fn trust_match(rule: &str, peer: &std::net::IpAddr) -> bool {
    let rule = rule.trim();
    if rule.is_empty() {
        return false;
    }
    if let Ok(net) = rule.parse::<ipnet::IpNet>() {
        return net.contains(peer);
    }
    rule.parse::<std::net::IpAddr>()
        .is_ok_and(|addr| &addr == peer)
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
        // 미들웨어가 프록시를 걷어낸 값을 먼저 쓴다.
        if let Some(resolved) = parts.extensions.get::<ClientIp>() {
            return Ok(Self(resolved.0.clone()));
        }
        let ip = parts
            .extensions
            .get::<ConnectInfo<std::net::SocketAddr>>()
            .map(|c| c.0.ip().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        Ok(Self(ip))
    }
}
