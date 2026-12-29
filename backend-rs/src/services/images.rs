//! 이미지 업로드 검사·전처리. Python `routers/_image.py`의 `check_image`,
//! `providers/vision/qwen.py`·`providers/ocr/surya.py`의 `prepare_image`,
//! `services/chat_photo.py`의 `shrink_photo`에 대응한다.
//!
//! macOS는 `sips` 자식 프로세스로 JPEG·HEIC·TIFF 디코드와
//! 리사이즈·회전·인코드를 한다 (EXIF 방향은 sips가 자동 반영을 안 해서
//! Rust에서 직접 읽어 `-r`·`-f`로 넘긴다).
//! macOS 바깥(Windows 등)은 `image` 크레이트로 같은 일을 한다:
//! JPEG·PNG·TIFF 읽기, EXIF 회전, 리사이즈, JPEG·PNG 쓰기.
//! HEIC 디코더는 크레이트에 없어 바깥에서는 미지원이다.

use serde_json::json;

#[cfg(target_os = "macos")]
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(target_os = "macos")]
use tokio::process::Command;

use crate::errors::AppError;

/// 10MB. Python `routers/_image.py`의 `MAX_IMAGE_BYTES`와 같다.
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// 이미지 파일인지, 10MB 이하인지 확인한다.
/// Python `check_image`와 상수·메시지·코드·상태가 같다.
pub fn check_image(content_type: Option<&str>, len: usize) -> Result<(), AppError> {
    if !content_type.unwrap_or("").starts_with("image/") {
        return Err(
            AppError::new("INVALID_FILE", "이미지 파일만 올릴 수 있습니다.", 400)
                .with_details(json!({"content_type": content_type})),
        );
    }
    if len > MAX_IMAGE_BYTES {
        return Err(AppError::new(
            "PAYLOAD_TOO_LARGE",
            "이미지는 10MB 이하만 올릴 수 있습니다.",
            413,
        ));
    }
    Ok(())
}

/// Python `prepare_image`들과 같은 읽기 실패 (`INVALID_IMAGE` 400).
/// Windows를 포함한 macOS 바깥에서도 같은 코드로 돌려준다.
fn invalid_image() -> AppError {
    AppError::new(
        "INVALID_IMAGE",
        "사진을 읽을 수 없습니다. JPG나 PNG 사진을 올려 주세요.",
        400,
    )
}

/// JPEG APP1 Exif에서 방향 값을 읽는다 (1~8, 없거나 깨지면 1).
/// PNG eXIf는 범위 밖이라 읽지 않는다 (휴대폰 사진은 JPEG·HEIC 위주라 판단).
fn exif_orientation(data: &[u8]) -> u16 {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return 1;
    }
    let mut pos = 2;
    while pos + 4 <= data.len() {
        if data[pos] != 0xFF {
            return 1;
        }
        let marker = data[pos + 1];
        // 본문(SOS) 이후·파일 끝 이후는 헤더가 없다.
        if marker == 0xDA || marker == 0xD9 {
            return 1;
        }
        // 길이가 없는 마커 (JPEG 헤더에는 안 나오지만 안전망).
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            pos += 2;
            continue;
        }
        let len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        if len < 2 || pos + 2 + len > data.len() {
            return 1;
        }
        if marker == 0xE1
            && len >= 8
            && data[pos + 4..pos + 10] == *b"Exif\0\0"
            && let Some(v) = tiff_orientation(&data[pos + 10..pos + 2 + len])
        {
            return v;
        }
        pos += 2 + len;
    }
    1
}

/// TIFF 헤더(IFD0)에서 방향 태그(0x0112)를 찾는다.
fn tiff_orientation(tiff: &[u8]) -> Option<u16> {
    if tiff.len() < 8 {
        return None;
    }
    let le = match &tiff[0..4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let at16 = |o: usize| -> Option<u16> {
        let b: [u8; 2] = tiff.get(o..o + 2)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let at32 = |o: usize| -> Option<u32> {
        let b: [u8; 4] = tiff.get(o..o + 4)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let ifd = at32(4)? as usize;
    let count = at16(ifd)? as usize;
    for i in 0..count {
        let entry = ifd + 2 + i * 12;
        // SHORT형 하나짜리 방향 값만 읽는다.
        if at16(entry)? == 0x0112 && at16(entry + 2)? == 3 {
            let raw = tiff.get(entry + 8..entry + 12)?;
            // SHORT 값은 4바이트 자리 안에 바로 들어간다 (앞쪽·뒤쪽은 엔디언 따라 다름).
            let v = if le {
                u16::from_le_bytes([raw[0], raw[1]])
            } else {
                u16::from_be_bytes([raw[2], raw[3]])
            };
            return if (1..=8).contains(&v) { Some(v) } else { None };
        }
    }
    None
}

/// EXIF 방향 → sips 인자. `-r`은 시계 방향 각도, `-f`는 뒤집기다.
/// 5·7(뒤집기+회전)은 `-f` 뒤에 `-r`을 걸고 둔다 (sips 안의 적용 순서 가정이므로 한계로 기록).
#[cfg(target_os = "macos")]
fn sips_rotation(orientation: u16) -> Vec<String> {
    let flag = |parts: &[&str]| parts.iter().map(|s| (*s).to_string()).collect();
    match orientation {
        2 => flag(&["-f", "horizontal"]),
        3 => flag(&["-r", "180"]),
        4 => flag(&["-f", "vertical"]),
        5 => flag(&["-f", "horizontal", "-r", "90"]),
        6 => flag(&["-r", "90"]),
        7 => flag(&["-f", "horizontal", "-r", "270"]),
        8 => flag(&["-r", "270"]),
        _ => Vec::new(),
    }
}

#[cfg(target_os = "macos")]
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 겹치지 않는 임시 경로를 만든다.
#[cfg(target_os = "macos")]
fn tmp_path(ext: &str) -> PathBuf {
    let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("ufill-img-{}-{n}.{ext}", std::process::id()))
}

/// 매직 바이트로 확장자를 추정한다 (sips는 내용을 보지만 판별 힌트로 둔다).
#[cfg(target_os = "macos")]
fn sniff_ext(data: &[u8]) -> &'static str {
    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        "jpg"
    } else if data.len() >= 8 && data[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        "png"
    } else if data.len() >= 12 && data[4..8] == *b"ftyp" {
        "heic"
    } else if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        "tif"
    } else {
        "bin"
    }
}

/// 다 쓴 임시 파일을 지운다.
#[cfg(target_os = "macos")]
struct TempFiles(Vec<PathBuf>);

#[cfg(target_os = "macos")]
impl Drop for TempFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// `sips`를 띄워 끝날 때까지 기다린다. `prepare_*`가 동기 함수라 별 스레드에서
/// 현재 스레드용 런타임으로 `tokio::process`를 돌린다 (호출 쪽 런타임 종류와 무관).
/// `output()`은 호출한 자리에서 바로 띄우므로(tokio 1.55) `async` 블록 안에서
/// 호출해야 한다. 바깥에서 호출하면 런타임 바깥에서 띄우게 되어 실패한다.
#[cfg(target_os = "macos")]
fn sips(args: &[String]) -> std::io::Result<std::process::Output> {
    let args = args.to_vec();
    std::thread::scope(|scope| {
        scope
            .spawn(move || -> std::io::Result<std::process::Output> {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                rt.block_on(async { Command::new("sips").args(&args).output().await })
            })
            .join()
            .map_err(|_| std::io::Error::other("sips 스레드 실패"))?
    })
}

/// sips로 가로·세로를 읽는다. 못 읽으면 디코드 실패로 본다.
#[cfg(target_os = "macos")]
fn sips_size(path: &std::path::Path) -> Result<(u32, u32), AppError> {
    let out = sips(&[
        "-g".to_string(),
        "pixelWidth".to_string(),
        "-g".to_string(),
        "pixelHeight".to_string(),
        path.to_string_lossy().into_owned(),
    ])
    .map_err(|_| invalid_image())?;
    if !out.status.success() {
        return Err(invalid_image());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (mut width, mut height) = (None, None);
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("pixelWidth:") {
            width = v.trim().parse().ok();
        }
        if let Some(v) = line.strip_prefix("pixelHeight:") {
            height = v.trim().parse().ok();
        }
    }
    match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Ok((w, h)),
        _ => Err(invalid_image()),
    }
}

/// EXIF 방향을 바로잡은 PNG 임시 파일을 만든다. 방향이 1이면 `None` (원본 그대로).
/// PNG 같은 중간 단계는 무손실이라 JPEG 화질은 마지막 인코드에서 한 번만 깎인다.
#[cfg(target_os = "macos")]
fn normalize_orientation(
    src: &std::path::Path,
    orientation: u16,
) -> Result<Option<PathBuf>, AppError> {
    let mut args = sips_rotation(orientation);
    if args.is_empty() {
        return Ok(None);
    }
    args.extend(["-s", "format", "png"].iter().map(|s| (*s).to_string()));
    args.push(src.to_string_lossy().into_owned());
    args.push("--out".to_string());
    let dst = tmp_path("png");
    args.push(dst.to_string_lossy().into_owned());
    let out = sips(&args).map_err(|_| invalid_image())?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&dst);
        return Err(invalid_image());
    }
    Ok(Some(dst))
}

/// sips로 목표 크기에 맞춰 인코드하고 결과 바이트를 읽는다.
/// PNG 압축률(`compress_level`)과 JPEG `optimize`(허프만 최적화)는 sips에 없어 못 맞춘다 (한계로 기록).
#[cfg(target_os = "macos")]
fn sips_convert(
    src: &std::path::Path,
    width: u32,
    height: u32,
    format: &str,
    quality: Option<&str>,
    resize: bool,
) -> Result<Vec<u8>, AppError> {
    let dst = tmp_path(if format == "png" { "png" } else { "jpg" });
    let mut args = vec!["-s".to_string(), "format".to_string(), format.to_string()];
    if let Some(q) = quality {
        args.extend(["-s", "formatOptions", q].iter().map(|s| (*s).to_string()));
    }
    if resize {
        // `-z`는 세로·가로 순서다.
        args.extend(
            ["-z", &height.to_string(), &width.to_string()]
                .iter()
                .map(|s| (*s).to_string()),
        );
    }
    args.push(src.to_string_lossy().into_owned());
    args.push("--out".to_string());
    args.push(dst.to_string_lossy().into_owned());
    let out = sips(&args).map_err(|_| invalid_image())?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&dst);
        return Err(invalid_image());
    }
    let bytes = std::fs::read(&dst).map_err(|_| invalid_image())?;
    let _ = std::fs::remove_file(&dst);
    Ok(bytes)
}

/// 공통 뼈대: 임시 저장 → 방향 바로잡기 → 목표 크기 계산 → sips 리사이즈·인코드.
/// `target`은 방향 반영 뒤의 크기에서 목표 크기를 정한다.
#[cfg(target_os = "macos")]
fn prepare_macos(
    image: &[u8],
    target: &dyn Fn(u32, u32) -> (u32, u32),
    format: &str,
    quality: Option<&str>,
) -> Result<Vec<u8>, AppError> {
    if image.is_empty() {
        return Err(invalid_image());
    }
    let mut temps = TempFiles(Vec::new());
    let src = tmp_path(sniff_ext(image));
    std::fs::write(&src, image).map_err(|_| invalid_image())?;
    temps.0.push(src.clone());
    let (raw_w, raw_h) = sips_size(&src)?;
    let orientation = exif_orientation(image);
    // 5·6·7·8은 가로·세로가 뒤바뀐다.
    let (eff_w, eff_h) = if matches!(orientation, 5..=8) {
        (raw_h, raw_w)
    } else {
        (raw_w, raw_h)
    };
    let from = match normalize_orientation(&src, orientation)? {
        Some(path) => {
            temps.0.push(path.clone());
            path
        }
        None => src.clone(),
    };
    let (dst_w, dst_h) = target(eff_w, eff_h);
    sips_convert(
        &from,
        dst_w,
        dst_h,
        format,
        quality,
        (dst_w, dst_h) != (eff_w, eff_h),
    )
}

/// EXIF 방향 바로잡기 (`image` 회전은 시계 방향 기준).
/// 5·7은 뒤집기+회전 합성이다 (Pillow `exif_transpose`와 같은 좌표로 직접 대조함).
#[cfg(not(target_os = "macos"))]
fn apply_orientation(img: image::RgbImage, orientation: u16) -> image::RgbImage {
    use image::imageops::{flip_horizontal, flip_vertical, rotate90, rotate180, rotate270};
    match orientation {
        2 => flip_horizontal(&img),
        3 => rotate180(&img),
        4 => flip_vertical(&img),
        5 => rotate270(&flip_horizontal(&img)),
        6 => rotate90(&img),
        7 => rotate90(&flip_horizontal(&img)),
        8 => rotate270(&img),
        _ => img,
    }
}

/// 공통 뼈대 (macOS 바깥): 메모리에서 읽기 → 방향 바로잡기 → 목표 크기 계산 → 리사이즈·인코드.
/// 목표 크기 식은 mac 쪽과 같은 값이다 (바꾸면 양쪽 함께 고칠 것).
#[cfg(not(target_os = "macos"))]
fn prepare_other(
    image: &[u8],
    target: &dyn Fn(u32, u32) -> (u32, u32),
    format: &str,
    quality: Option<u8>,
) -> Result<Vec<u8>, AppError> {
    if image.is_empty() {
        return Err(invalid_image());
    }
    // JPEG·PNG·TIFF 등을 읽는다. HEIC은 디코더가 없어 여기서 걸러진다.
    let decoded = image::load_from_memory(image).map_err(|_| invalid_image())?;
    let (raw_w, raw_h) = (decoded.width(), decoded.height());
    if raw_w == 0 || raw_h == 0 {
        return Err(invalid_image());
    }
    let rgb = apply_orientation(decoded.to_rgb8(), exif_orientation(image));
    let (eff_w, eff_h) = (rgb.width(), rgb.height());
    let (dst_w, dst_h) = target(eff_w, eff_h);
    if dst_w == 0 || dst_h == 0 {
        return Err(invalid_image());
    }
    let rgb = if (dst_w, dst_h) != (eff_w, eff_h) {
        image::imageops::resize(&rgb, dst_w, dst_h, image::imageops::FilterType::Lanczos3)
    } else {
        rgb
    };
    use image::ImageEncoder;
    let mut out = Vec::new();
    if format == "png" {
        // Python `compress_level=1`(빠름)에 맞춘다.
        let enc = image::codecs::png::PngEncoder::new_with_quality(
            &mut out,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::Adaptive,
        );
        enc.write_image(rgb.as_raw(), dst_w, dst_h, image::ExtendedColorType::Rgb8)
            .map_err(|_| invalid_image())?;
    } else {
        let enc =
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.unwrap_or(90));
        enc.write_image(rgb.as_raw(), dst_w, dst_h, image::ExtendedColorType::Rgb8)
            .map_err(|_| invalid_image())?;
    }
    Ok(out)
}

/// 사진을 긴 쪽 1024px JPEG로 맞춘다 (휴대폰 사진의 회전 정보도 반영).
/// Python `providers/vision/qwen.py`의 `prepare_image`와 같다.
pub fn prepare_qwen(image: &[u8]) -> Result<Vec<u8>, AppError> {
    #[cfg(target_os = "macos")]
    {
        prepare_macos(
            image,
            &|w, h| {
                // 긴 쪽 (실측 시험과 같은 크기).
                const LONG_SIDE: u32 = 1024;
                let long = w.max(h);
                if long <= LONG_SIDE {
                    // `thumbnail`은 작은 사진은 키우지 않는다.
                    (w, h)
                } else {
                    // `thumbnail`은 반올림이다 (실측: 1200x800 → 1024x683).
                    let scale = f64::from(LONG_SIDE) / f64::from(long);
                    (
                        (f64::from(w) * scale).round() as u32,
                        (f64::from(h) * scale).round() as u32,
                    )
                }
            },
            "jpeg",
            Some("90"),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        // mac 쪽과 같은 식 (긴 쪽 1024, 작으면 그대로, 반올림).
        prepare_other(
            image,
            &|w, h| {
                const LONG_SIDE: u32 = 1024;
                let long = w.max(h);
                if long <= LONG_SIDE {
                    (w, h)
                } else {
                    let scale = f64::from(LONG_SIDE) / f64::from(long);
                    (
                        (f64::from(w) * scale).round() as u32,
                        (f64::from(h) * scale).round() as u32,
                    )
                }
            },
            "jpeg",
            Some(90),
        )
    }
}

/// 사진을 Surya가 잘 읽는 크기로 맞춰 PNG로 돌려준다 (작으면 키우고, 너무 크면 줄임).
/// Python `providers/ocr/surya.py`의 `prepare_image`와 같다 (`min_width`는 1440 고정).
/// sips에 리샘플 필터 지정이 없어 LANCZOS와 정확히는 다를 수 있다 (한계로 기록).
pub fn prepare_surya(image: &[u8]) -> Result<Vec<u8>, AppError> {
    #[cfg(target_os = "macos")]
    {
        prepare_macos(
            image,
            &|w, h| {
                // 사진 크기: 폭이 이보다 작으면 키운다.
                const MIN_WIDTH: u32 = 1440;
                // surya 패키지의 scale_to_fit과 같은 상한(약 630만 화소)과 28px 칸 맞춤.
                const MAX_PIXELS: f64 = (3072 * 2048) as f64;
                const GRID: u32 = 28;
                let mut scale = 1.0;
                if w < MIN_WIDTH {
                    scale = f64::from(MIN_WIDTH) / f64::from(w);
                }
                if (f64::from(w) * scale) * (f64::from(h) * scale) > MAX_PIXELS {
                    scale = (MAX_PIXELS / (f64::from(w) * f64::from(h))).sqrt();
                }
                // Python `round`은 은행원 반올림이라 `round_ties_even`으로 맞춘다.
                let grid_w = ((f64::from(w) * scale / f64::from(GRID)).round_ties_even() as u32
                    * GRID)
                    .max(GRID);
                let grid_h = ((f64::from(h) * scale / f64::from(GRID)).round_ties_even() as u32
                    * GRID)
                    .max(GRID);
                (grid_w, grid_h)
            },
            "png",
            None,
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        // mac 쪽과 같은 식 (최소폭 1440·화소 상한·28칸, 은행원 반올림).
        prepare_other(
            image,
            &|w, h| {
                const MIN_WIDTH: u32 = 1440;
                const MAX_PIXELS: f64 = (3072 * 2048) as f64;
                const GRID: u32 = 28;
                let mut scale = 1.0;
                if w < MIN_WIDTH {
                    scale = f64::from(MIN_WIDTH) / f64::from(w);
                }
                if (f64::from(w) * scale) * (f64::from(h) * scale) > MAX_PIXELS {
                    scale = (MAX_PIXELS / (f64::from(w) * f64::from(h))).sqrt();
                }
                let grid_w = ((f64::from(w) * scale / f64::from(GRID)).round_ties_even() as u32
                    * GRID)
                    .max(GRID);
                let grid_h = ((f64::from(h) * scale / f64::from(GRID)).round_ties_even() as u32
                    * GRID)
                    .max(GRID);
                (grid_w, grid_h)
            },
            "png",
            None,
        )
    }
}

/// 대화에 남길 보기용 사진을 만든다 (돌아간 사진은 바로 세우고, 긴 쪽 1600px JPEG).
/// 읽지 못하면 `None` — 사진 없이 카드만 남긴다. Python `shrink_photo`와 같다.
pub fn shrink_photo(image: &[u8]) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        prepare_macos(
            image,
            &|w, h| {
                // 대화에 남기는 사진: 긴 쪽 1600px JPEG.
                const KEEP_SIDE: u32 = 1600;
                let long = w.max(h);
                if long <= KEEP_SIDE {
                    (w, h)
                } else {
                    // `thumbnail`은 반올림이다 (실측: 3000x2000 → 1600x1067).
                    let scale = f64::from(KEEP_SIDE) / f64::from(long);
                    (
                        (f64::from(w) * scale).round() as u32,
                        (f64::from(h) * scale).round() as u32,
                    )
                }
            },
            "jpeg",
            Some("80"),
        )
        .ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        // mac 쪽과 같은 식 (긴 쪽 1600, 작으면 그대로, 반올림).
        prepare_other(
            image,
            &|w, h| {
                const KEEP_SIDE: u32 = 1600;
                let long = w.max(h);
                if long <= KEEP_SIDE {
                    (w, h)
                } else {
                    let scale = f64::from(KEEP_SIDE) / f64::from(long);
                    (
                        (f64::from(w) * scale).round() as u32,
                        (f64::from(h) * scale).round() as u32,
                    )
                }
            },
            "jpeg",
            Some(80),
        )
        .ok()
    }
}
