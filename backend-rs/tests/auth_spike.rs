//! auth 스파이크: 기존 bcrypt 해시·JWT가 Rust에서 그대로 검증되는지 확인한다.
//!
//! Python 벡터는 `backend/.venv`로 `app.core.security`에서 뽑았다
//! (만든 스크립트는 `$TMPDIR/spike_vectors.py`, 저장소 밖 일회용).
//! `T_VALID_STABLE`만 만료가 2100년이라 고정값으로 박았고, 나머지는
//! 거절 케이스라 시간이 지나도 그대로 실패한다.

use chrono::{TimeZone, Utc};

use ufill::auth;

// Python `hash_password("올바른비밀번호123")` 결과 ($2b$, 비용 12).
const PYTHON_HASH: &str = "$2b$12$8DEt/eqwhZfS92oQIIEbBeGxRLRY0PbrLGh2e3mZ3beGGAoo/Xc5K";
// 서명 비밀. 시험용이라 테스트에 함께 둔다 (실서비스 키가 아님).
const SPIKE_SECRET: &str = "u-fill-auth-spike-secret";
// Python이 직접 박은 토큰들 (`login_at` 1766000000, HS256).
const T_VALID_STABLE: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiI0MiIsInNpZCI6InNwaWtlLXNpZC0xIiwiaWF0IjoxNzY2MDAwMDAwLCJleHAiOjQxMDI0NDQ4MDAsImxvZ2luX2F0IjoxNzY2MDAwMDAwfQ.954qSmzRXzwhw9kTPe_Q4L16m9W4Zblg7XOkp8bG4qs";
const T_EXPIRED: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiI0MiIsInNpZCI6InNwaWtlLXNpZC0xIiwiaWF0IjoxMDAwMDAwMDAwLCJleHAiOjEwMDAwMDAwMDAsImxvZ2luX2F0IjoxNzY2MDAwMDAwfQ.0bui2XR5ZWBXU16zk75JGJZ2RofC_g8E_Mlul0LJcuQ";
const T_TAMPERED: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiI0MiIsInNpZCI6InNwaWtlLXNpZC0xIiwiaWF0IjoxNzY2MDAwMDAwLCJleHAiOjQxMDI0NDQ4MDAsImxvZ2luX2F0IjoxNzY2MDAwMDAwfQ.954qSmzRXzwhw9kTPe_Q4L16m9W4Zblg7XOkp8bG4qa";
const T_WRONGSECRET: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiI0MiIsInNpZCI6InNwaWtlLXNpZC0xIiwiaWF0IjoxNzY2MDAwMDAwLCJleHAiOjQxMDI0NDQ4MDAsImxvZ2luX2F0IjoxNzY2MDAwMDAwfQ.bVpzvpGBwoBl69Mgd5hQN2tLAAnJYYyXFPoxbJQm3WM";
const T_NOSID: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiI0MiIsImlhdCI6MTc2NjAwMDAwMCwiZXhwIjo0MTAyNDQ0ODAwLCJsb2dpbl9hdCI6MTc2NjAwMDAwMH0.bM0DPjguyfsL8bj8JOzeG3qLvXYHcJg81z8SMX7CcE4";
const T_NOLOGINAT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiI0MiIsInNpZCI6InNwaWtlLXNpZC0xIiwiaWF0IjoxNzY2MDAwMDAwLCJleHAiOjQxMDI0NDQ4MDB9.08MYI4394VoBH-TShBAfN_lNKARTfcUZyeab_XapB4I";

#[test]
fn spike_파이썬_해시를_러스트가_검증한다() {
    assert!(auth::verify_password("올바른비밀번호123", PYTHON_HASH));
    assert!(!auth::verify_password("틀린비밀번호", PYTHON_HASH));
    assert!(!auth::verify_password("올바른비밀번호123", "깨진해시"));
    // Rust가 만든 해시도 같은 방식으로 검증된다.
    let mine = auth::hash_password("올바른비밀번호123");
    assert!(
        mine.starts_with("$2b$"),
        "Python과 같은 $2b$ 형식이어야 한다"
    );
    assert!(auth::verify_password("올바른비밀번호123", &mine));
    assert!(!auth::verify_password("틀린비밀번호", &mine));
    // 없는 계정용 더미 검증이 패닉 없이 돈다.
    auth::verify_against_dummy("아무거나");
}

#[test]
fn spike_파이썬_토큰을_러스트가_검증한다() {
    let claims = auth::decode_access_token(T_VALID_STABLE, SPIKE_SECRET).expect("유효해야 한다");
    assert_eq!(claims.subject, "42");
    assert_eq!(claims.sid, "spike-sid-1");
    assert_eq!(claims.login_at, Utc.timestamp_opt(1766000000, 0).unwrap());

    // 거절 6종: 만료·변조·다른 비밀·sid 없음·login_at 없음·깨진 문자열.
    for bad in [
        T_EXPIRED,
        T_TAMPERED,
        T_WRONGSECRET,
        T_NOSID,
        T_NOLOGINAT,
        "깨진토큰",
    ] {
        assert!(
            auth::decode_access_token(bad, SPIKE_SECRET).is_none(),
            "거절돼야 한다: {bad}"
        );
    }
    // 비밀키가 다르면 유효 토큰도 거절된다.
    assert!(auth::decode_access_token(T_VALID_STABLE, "다른-비밀").is_none());
}

#[test]
fn spike_슬라이딩갱신과_절대수명() {
    // 갱신: 같은 sid·login_at으로 만료만 연장된다.
    let first_login = Utc.timestamp_opt(1766000000, 0).unwrap();
    let old = auth::create_access_token("7", "sid-9", SPIKE_SECRET, 60, Some(first_login));
    let fresh = auth::create_access_token("7", "sid-9", SPIKE_SECRET, 60, Some(first_login));
    let old_claims = auth::decode_access_token(&old, SPIKE_SECRET).expect("옛 토큰");
    let fresh_claims = auth::decode_access_token(&fresh, SPIKE_SECRET).expect("새 토큰");
    assert_eq!(
        fresh_claims.login_at, old_claims.login_at,
        "최초 로그인은 물려받는다"
    );
    assert_eq!(fresh_claims.sid, "sid-9");

    // 절대 수명: 24시간이 지나면 재로그인이다.
    let now = Utc::now();
    let day_ago = now - chrono::Duration::hours(25);
    let hour_ago = now - chrono::Duration::hours(1);
    assert!(auth::session_expired(day_ago, now, 24));
    assert!(!auth::session_expired(hour_ago, now, 24));
}
