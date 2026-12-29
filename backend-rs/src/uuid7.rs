//! UUIDv7 생성 (시간순 정렬 식별자). Python `core/uuid7.py`의 `uuid7hex()`를 옮긴 것이다.
//!
//! Python 원본 비트 배치 (128비트, 앞이 상위 비트):
//!
//! ```text
//! 비트 127..80 : 48비트 밀리초 시각 (`time.time() * 1000 & 0xFFFFFFFFFFFF`)
//! 비트 79..76  : 버전 4비트, 고정 `0111` (= 7)
//! 비트 75..64  : 12비트 난수 (`os.urandom(2) & 0x0FFF`)
//! 비트 63..62  : 변형 2비트, 고정 `10`
//! 비트 61..0   : 62비트 난수 (`os.urandom(8) & 0x3FFFFFFFFFFFFFFF`)
//! value = (ts << 80) | (0x7 << 76) | (rand_a << 64) | (0x2 << 62) | rand_b
//! ```
//!
//! 버전 니블(12번째 hex 문자 `'7'`)과 변형 비트(16번째 hex 문자 `8`/`9`/`a`/`b`)의
//! 바이트 위치는 Python과 동일하다. 저장·조회는 하이픈 없는 32자리 hex 고정길이로 한다.
//!
//! `rand` 크레이트를 쓰지 않으므로 난수는 std만으로 만든다:
//! 현재 시각(나노초) + 프로세스 ID + 호출 카운터를 섞어 splitmix64로 펼친다.
//! 암호학적 난수가 아니라 식별자용이다 (Python처럼 세션·블록 키에 쓴다).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 호출마다 1씩 오른다. 같은 밀리초 안의 호출을 구분한다.
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// splitmix64: 64비트 값을 고르게 펼친다 (시드 혼합용).
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// UUIDv7를 32자리 hex 문자열로 돌려준다 (Python `uuid7hex()`와 같은 형식).
pub fn uuid7hex() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
        & 0xFFFF_FFFF_FFFF; // 48비트 밀리초 시각
    let pid = std::process::id() as u64;
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    // 시간·PID·카운터를 섞어 두 난수 조각을 뽑는다.
    let rand_a = splitmix64(ms ^ pid.wrapping_add(n)) & 0x0FFF; // 12비트
    let rand_b = splitmix64(n.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(ms ^ pid))
        & 0x3FFF_FFFF_FFFF_FFFF; // 62비트
    let value = ((ms as u128) << 80)
        | (0x7u128 << 76)
        | ((rand_a as u128) << 64)
        | (0x2u128 << 62)
        | (rand_b as u128);
    format!("{value:032x}")
}
