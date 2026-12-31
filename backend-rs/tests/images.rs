//! 이미지 파이프라인 테스트. 준비 함수 검사는 전 플랫폼에서 돈다
//! (macOS는 sips, 바깥은 `image` 크레이트 — 크기·회전·형식이 같아야 한다).
//!
//! PNG 고정물은 직접 만든다 (무압축이라 작고 빠름). EXIF 검사는
//! `image` 크레이트로 JPEG을 만든 뒤 APP1 조각을 끼워 넣는다.

use ufill::services::images::{self, MAX_IMAGE_BYTES};

/// CRC32 (ISO 3309). 테이블 없이 비트 연산으로.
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
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut s) = (1u32, 0u32);
    for &b in data {
        a = (a + u32::from(b)) % 65521;
        s = (s + a) % 65521;
    }
    (s << 16) | a
}

/// PNG 청크 하나를 붙인다.
fn chunk(kind: &[u8; 4], data: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut covered = Vec::with_capacity(4 + data.len());
    covered.extend_from_slice(kind);
    covered.extend_from_slice(data);
    out.extend_from_slice(&crc32(&covered).to_be_bytes());
}

/// 단색 RGB PNG를 만든다 (무압축 저장 블록 — 디코더가 읽는 데 충분).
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
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 33 || png[0..8] != *b"\x89PNG\r\n\x1a\n" || png[12..16] != *b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((w, h))
}

/// 가로 그라데이션 RGB PNG (x=0 검정 → x=w-1 흰색, Python 실측 고정물과 같은 식).
fn gradient_png(width: u32, height: u32) -> Vec<u8> {
    let mut row = vec![0]; // 필터 없음
    for x in 0..width {
        let v = (u64::from(x) * 255 / u64::from(width - 1)) as u8;
        row.extend_from_slice(&[v, v, v]);
    }
    let mut raw = Vec::with_capacity(row.len() * height as usize);
    for _ in 0..height {
        raw.extend_from_slice(&row);
    }
    let checksum = adler32(&raw);
    let mut stream = vec![0x78, 0x01];
    let pieces: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, piece) in pieces.iter().enumerate() {
        stream.push(u8::from(i + 1 == pieces.len()));
        stream.extend_from_slice(&(piece.len() as u16).to_le_bytes());
        stream.extend_from_slice(&(!(piece.len() as u16)).to_le_bytes());
        stream.extend_from_slice(piece);
    }
    stream.extend_from_slice(&checksum.to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr, &mut png);
    chunk(b"IDAT", &stream, &mut png);
    chunk(b"IEND", &[], &mut png);
    png
}

/// 결과 JPEG의 가로·세로를 SOF 마커에서 읽는다.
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
#[test]
fn surya_upscales_small_png() {
    let out = images::prepare_surya(&solid_png(100, 50, 200, 30, 30)).expect("작은 PNG 준비 실패");
    assert_eq!(&out[0..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(png_size(&out), Some((1428, 728)));
}

/// 작은 PNG는 Qwen이 키우지 않고 JPEG로만 바꾼다.
#[test]
fn qwen_keeps_small_png_size() {
    let out = images::prepare_qwen(&solid_png(100, 50, 30, 200, 30)).expect("작은 PNG 준비 실패");
    assert_eq!(&out[0..2], &[0xFF, 0xD8]);
    assert_eq!(jpeg_size(&out), Some((100, 50)));
}

/// 큰 사진은 shrink가 긴 쪽 1600으로 줄이고 JPEG로 남긴다: 2000x1000 → 1600x800.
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

/// 왼쪽 빨강·오른쪽 검정 JPEG에 EXIF 방향을 박는다 (SOI 바로 뒤 APP1 조각).
fn jpeg_with_exif(width: u32, height: u32, orientation: u16) -> Vec<u8> {
    let mut img = image::RgbImage::new(width, height);
    for (x, _y, px) in img.enumerate_pixels_mut() {
        *px = if x < width / 2 {
            image::Rgb([255, 0, 0])
        } else {
            image::Rgb([0, 0, 0])
        };
    }
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 95)
        .encode(img.as_raw(), width, height, image::ExtendedColorType::Rgb8)
        .expect("JPEG 고정물 만들기 실패");
    // TIFF (리틀엔디언): 방향 태그 하나짜리 IFD.
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&0x0112u16.to_le_bytes());
    tiff.extend_from_slice(&3u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&orientation.to_le_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_le_bytes());
    let mut app1 = vec![0xFF, 0xE1];
    app1.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
    app1.extend_from_slice(b"Exif\0\0");
    app1.extend_from_slice(&tiff);
    let mut out = jpg[..2].to_vec();
    out.extend_from_slice(&app1);
    out.extend_from_slice(&jpg[2..]);
    out
}

/// 디코드한 JPEG의 위·아래 절반 빨강 평균.
fn red_top_bottom(jpg: &[u8]) -> (f64, f64) {
    let img = image::load_from_memory(jpg)
        .expect("결과 JPEG 읽기 실패")
        .to_rgb8();
    let (w, h) = (img.width(), img.height());
    let (mut top, mut bottom) = (0u64, 0u64);
    for (_, y, px) in img.enumerate_pixels() {
        if y < h / 2 {
            top += u64::from(px[0]);
        } else {
            bottom += u64::from(px[0]);
        }
    }
    let half = u64::from(w) * u64::from(h / 2);
    (top as f64 / half as f64, bottom as f64 / half as f64)
}

/// EXIF 6(시계 90도)은 세로로 세우고 왼쪽 빨강이 위로 간다: 100x50 → 50x100.
#[test]
fn exif_orientation_6_is_applied() {
    let out = images::prepare_qwen(&jpeg_with_exif(100, 50, 6)).expect("EXIF 6 준비 실패");
    assert_eq!(&out[0..2], &[0xFF, 0xD8]);
    assert_eq!(jpeg_size(&out), Some((50, 100)));
    let (top, bottom) = red_top_bottom(&out);
    assert!(top > 150.0, "위가 빨개야 함: {top}");
    assert!(bottom < 100.0, "아래는 검어야 함: {bottom}");
}

/// EXIF 8(반시계 90도)도 세로로 세우고 왼쪽 빨강이 아래로 간다: 100x50 → 50x100.
#[test]
fn exif_orientation_8_is_applied() {
    let out = images::prepare_qwen(&jpeg_with_exif(100, 50, 8)).expect("EXIF 8 준비 실패");
    assert_eq!(&out[0..2], &[0xFF, 0xD8]);
    assert_eq!(jpeg_size(&out), Some((50, 100)));
    let (top, bottom) = red_top_bottom(&out);
    assert!(top < 100.0, "위는 검어야 함: {top}");
    assert!(bottom > 150.0, "아래는 빨개야 함: {bottom}");
}

/// 밝기 두 숫자가 Python 실측과 같다 (그라데이션 100x80 → (242.0, 149.0)).
#[test]
fn vision_brightness_matches_python() {
    use ufill::providers::vision::brightness;
    let rgb = images::decode_oriented(&gradient_png(100, 80)).expect("그라데이션 읽기 실패");
    assert_eq!(brightness(&rgb), (242.0, 149.0));
    let dark = images::decode_oriented(&solid_png(100, 80, 10, 10, 10)).expect("어두운 읽기 실패");
    assert_eq!(brightness(&dark), (10.0, 10.0));
}

/// 어두우면 밝히고, 너무 어두우면 422다 (Python `prepare_image`와 같음).
#[test]
fn vision_prepare_brightens_and_rejects_dark() {
    use ufill::providers::vision::prepare_image;
    // 밝으면 그대로 JPEG로만.
    let (jpg, brightened) =
        prepare_image(&solid_png(100, 80, 200, 200, 200)).expect("밝은 준비 실패");
    assert!(!brightened);
    assert_eq!(&jpg[0..2], &[0xFF, 0xD8]);
    assert_eq!(jpeg_size(&jpg), Some((100, 80)));
    // 어두우면 밝히고 표시한다.
    let (jpg, brightened) =
        prepare_image(&solid_png(100, 80, 70, 70, 70)).expect("어두운 준비 실패");
    assert!(brightened);
    let lit = image::load_from_memory(&jpg).expect("JPEG 읽기").to_rgb8();
    let mean: f64 = lit
        .pixels()
        .map(|p| f64::from(p.0[0]) + f64::from(p.0[1]) + f64::from(p.0[2]))
        .sum::<f64>()
        / (3.0 * f64::from(lit.width() * lit.height()));
    assert!(mean > 100.0, "밝혀져야 함: {mean}");
    // 너무 어두우면 다시 찍으라고 한다.
    let err = prepare_image(&solid_png(100, 80, 10, 10, 10)).expect_err("거절해야 함");
    assert_eq!(err.code, "PHOTO_TOO_DARK");
    assert_eq!(err.status, 422);
    // 읽지 못하면 400이다.
    let err = prepare_image(b"not-an-image").expect_err("거절해야 함");
    assert_eq!(err.code, "INVALID_IMAGE");
}

/// 큰 사진은 긴 쪽 1024px로 줄인다 (작으면 키우지 않음).
#[test]
fn vision_prepare_caps_long_side() {
    use ufill::providers::vision::prepare_image;
    let (jpg, _) = prepare_image(&solid_png(2000, 1000, 200, 200, 200)).expect("큰 준비 실패");
    assert_eq!(jpeg_size(&jpg), Some((1024, 512)));
}
