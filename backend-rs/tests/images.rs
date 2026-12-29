//! 이미지 파이프라인 테스트. sips를 쓰는 준비 함수 검사는 macOS에서만 돈다.
//!
//! `image` 크레이트 없이 PNG 고정물을 직접 만든다 (새 의존성 금지).

use ufill::services::images::{self, MAX_IMAGE_BYTES};

/// CRC32 (ISO 3309). 테이블 없이 비트 연산으로.
#[cfg(target_os = "macos")]
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if crc & 1 == 1 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    crc ^ 0xFFFF_FFFF
}

/// Adler32 (zlib 꼬리).
#[cfg(target_os = "macos")]
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut s) = (1u32, 0u32);
    for &b in data {
        a = (a + u32::from(b)) % 65521;
        s = (s + a) % 65521;
    }
    (s << 16) | a
}

/// PNG 청크 하나를 붙인다.
#[cfg(target_os = "macos")]
fn chunk(kind: &[u8; 4], data: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut covered = Vec::with_capacity(4 + data.len());
    covered.extend_from_slice(kind);
    covered.extend_from_slice(data);
    out.extend_from_slice(&crc32(&covered).to_be_bytes());
}

/// 단색 RGB PNG를 만든다 (무압축 저장 블록 — sips가 읽는 데 충분).
#[cfg(target_os = "macos")]
fn solid_png(width: u32, height: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut row = vec![0]; // 필터 없음
    for _ in 0..width {
        row.extend_from_slice(&[r, g, b]);
    }
    let mut raw = Vec::with_capacity(row.len() * height as usize);
    for _ in 0..height {
        raw.extend_from_slice(&row);
    }
    let checksum = adler32(&raw);
    let mut stream = vec![0x78, 0x01]; // zlib 기본 헤더
    let pieces: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, piece) in pieces.iter().enumerate() {
        stream.push(u8::from(i + 1 == pieces.len())); // 마지막만 BFINAL
        stream.extend_from_slice(&(piece.len() as u16).to_le_bytes());
        stream.extend_from_slice(&(!(piece.len() as u16)).to_le_bytes());
        stream.extend_from_slice(piece);
    }
    stream.extend_from_slice(&checksum.to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8비트 RGB
    chunk(b"IHDR", &ihdr, &mut png);
    chunk(b"IDAT", &stream, &mut png);
    chunk(b"IEND", &[], &mut png);
    png
}

/// 결과 PNG의 가로·세로를 IHDR에서 읽는다.
#[cfg(target_os = "macos")]
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 33 || png[0..8] != *b"\x89PNG\r\n\x1a\n" || png[12..16] != *b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((w, h))
}

/// 결과 JPEG의 가로·세로를 SOF 마커에서 읽는다.
#[cfg(target_os = "macos")]
fn jpeg_size(jpg: &[u8]) -> Option<(u32, u32)> {
    if jpg.len() < 4 || jpg[0] != 0xFF || jpg[1] != 0xD8 {
        return None;
    }
    let mut pos = 2;
    while pos + 4 <= jpg.len() {
        if jpg[pos] != 0xFF {
            return None;
        }
        let marker = jpg[pos + 1];
        if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            pos += 2;
            continue;
        }
        let len = u16::from_be_bytes([jpg[pos + 2], jpg[pos + 3]]) as usize;
        if len < 2 || pos + 2 + len > jpg.len() {
            return None;
        }
        if matches!(marker, 0xC0..=0xC3) {
            if len < 7 {
                return None;
            }
            let h = u16::from_be_bytes([jpg[pos + 5], jpg[pos + 6]]) as u32;
            let w = u16::from_be_bytes([jpg[pos + 7], jpg[pos + 8]]) as u32;
            return Some((w, h));
        }
        pos += 2 + len;
    }
    None
}

#[test]
fn check_image_rejects_non_image() {
    for content_type in [None, Some("text/plain"), Some("application/json"), Some("")] {
        let err = images::check_image(content_type, 10).expect_err("이미지가 아닌데 통과함");
        assert_eq!(err.code, "INVALID_FILE");
        assert_eq!(err.status, 400);
    }
}

#[test]
fn check_image_allows_image_up_to_limit() {
    assert!(images::check_image(Some("image/jpeg"), 0).is_ok());
    assert!(images::check_image(Some("image/png"), MAX_IMAGE_BYTES).is_ok());
    assert!(images::check_image(Some("image/heic"), 100).is_ok());
}

#[test]
fn check_image_rejects_oversize() {
    let err = images::check_image(Some("image/jpeg"), MAX_IMAGE_BYTES + 1)
        .expect_err("10MB 초과인데 통과함");
    assert_eq!(err.code, "PAYLOAD_TOO_LARGE");
    assert_eq!(err.status, 413);
}

#[test]
fn broken_file_is_rejected() {
    let broken = b"not an image at all";
    assert_eq!(
        images::prepare_qwen(broken)
            .expect_err("깨진 파일인데 통과함")
            .code,
        "INVALID_IMAGE"
    );
    assert_eq!(
        images::prepare_surya(broken)
            .expect_err("깨진 파일인데 통과함")
            .code,
        "INVALID_IMAGE"
    );
    assert!(images::shrink_photo(broken).is_none());
    assert!(images::shrink_photo(&[]).is_none());
}

/// 작은 PNG는 Surya 최소폭(1440)·28칸 맞춤으로 커진다: 100x50 → 1428x728.
#[cfg(target_os = "macos")]
#[test]
fn surya_upscales_small_png() {
    let out = images::prepare_surya(&solid_png(100, 50, 200, 30, 30)).expect("작은 PNG 준비 실패");
    assert_eq!(&out[0..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(png_size(&out), Some((1428, 728)));
}

/// 작은 PNG는 Qwen이 키우지 않고 JPEG로만 바꾼다.
#[cfg(target_os = "macos")]
#[test]
fn qwen_keeps_small_png_size() {
    let out = images::prepare_qwen(&solid_png(100, 50, 30, 200, 30)).expect("작은 PNG 준비 실패");
    assert_eq!(&out[0..2], &[0xFF, 0xD8]);
    assert_eq!(jpeg_size(&out), Some((100, 50)));
}

/// 큰 사진은 shrink가 긴 쪽 1600으로 줄이고 JPEG로 남긴다: 2000x1000 → 1600x800.
#[cfg(target_os = "macos")]
#[test]
fn shrink_caps_long_side_at_1600() {
    let out = images::shrink_photo(&solid_png(2000, 1000, 30, 30, 200)).expect("큰 PNG 축소 실패");
    assert_eq!(&out[0..2], &[0xFF, 0xD8]);
    assert_eq!(jpeg_size(&out), Some((1600, 800)));
}

/// sips가 만든 HEIC를 Qwen 준비가 읽는다.
#[cfg(target_os = "macos")]
#[test]
fn qwen_reads_sips_made_heic() {
    let dir = std::env::temp_dir().join(format!("ufill-test-heic-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("임시 폴더 실패");
    let src = dir.join("src.png");
    let dst = dir.join("made.heic");
    std::fs::write(&src, solid_png(100, 50, 200, 30, 30)).expect("고정물 쓰기 실패");
    let status = std::process::Command::new("sips")
        .args([
            "-s",
            "format",
            "heic",
            src.to_str().expect("임시 경로"),
            "--out",
            dst.to_str().expect("임시 경로"),
        ])
        .status()
        .expect("sips 실행 실패");
    assert!(status.success(), "HEIC 고정물 만들기 실패");
    let heic = std::fs::read(&dst).expect("HEIC 읽기 실패");
    let out = images::prepare_qwen(&heic).expect("HEIC 읽기 실패");
    assert_eq!(&out[0..2], &[0xFF, 0xD8]);
    assert_eq!(jpeg_size(&out), Some((100, 50)));
    let _ = std::fs::remove_dir_all(&dir);
}
