//! 약국이 지금 열려 있는지 판정·거리 계산 (F13). 시각은 'HHMM', 자정을 넘기면 '2500' 또는 닫는 시각이 여는 시각보다 작다.

use std::sync::LazyLock;

use chrono::{FixedOffset, NaiveDateTime, Timelike};

/// 한국 표준시 (우리나라는 서머타임이 없다).
pub static KST: LazyLock<FixedOffset> =
    LazyLock::new(|| FixedOffset::east_opt(9 * 3600).expect("KST 오류"));
const _DAY: i32 = 24 * 60;

// open 영업 중 / before 영업 전 / closed 영업 끝 / unknown 운영 시간을 모름(전화 확인)
/// 영업 상태 ("open"·"before"·"closed"·"unknown").
pub type OpenStatus = &'static str;

/// 'HHMM'을 자정 기준 분으로. 모양이 아니면 None.
fn _minutes(hhmm: &str) -> Option<i32> {
    if hhmm.len() != 4 || !hhmm.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let h: i32 = hhmm[..2].parse().ok()?;
    let m: i32 = hhmm[2..].parse().ok()?;
    Some(h * 60 + m)
}

/// 오늘의 운영 시간과 지금 시각(KST)으로 판정한다.
pub fn open_status(open_time: &str, close_time: &str, now: &NaiveDateTime) -> OpenStatus {
    let (Some(start), Some(end)) = (_minutes(open_time), _minutes(close_time)) else {
        return "unknown";
    };
    if start == end {
        return "unknown";
    }
    let end = if end < start { end + _DAY } else { end };
    let current = now.time().hour() as i32 * 60 + now.time().minute() as i32;
    if start <= current && current < end {
        return "open";
    }
    if current >= end {
        return "closed";
    }
    // 새벽인데 자정을 넘겨 여는 약국: 어제 시간표를 모르므로 '영업 전'이라고 단정하지 않는다
    if current < end - _DAY {
        "unknown"
    } else {
        "before"
    }
}

/// 두 좌표의 직선거리(m).
pub fn distance_m(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> i64 {
    let p1 = lat1.to_radians();
    let p2 = lat2.to_radians();
    let h = ((p2 - p1) / 2.0).sin().powi(2)
        + p1.cos() * p2.cos() * ((lng2 - lng1).to_radians() / 2.0).sin().powi(2);
    _py_round(2.0 * 6_371_000.0 * h.sqrt().asin())
}

/// 파이썬 round()와 같은 반올림 (딱 절반은 짝수 쪽으로).
fn _py_round(x: f64) -> i64 {
    let f = x.floor();
    let d = x - f;
    if d < 0.5 {
        f as i64
    } else if d > 0.5 {
        f as i64 + 1
    } else if (f as i64) % 2 == 0 {
        f as i64
    } else {
        f as i64 + 1
    }
}
