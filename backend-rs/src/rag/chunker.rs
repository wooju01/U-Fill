//! 약 정보 본문을 검색용 청크로 자른다. Python `rag/chunker.py`의 Rust 대응이다.

use crate::errors::AppError;

/// 기본 청크 최대 글자 수. Python `chunk_text(max_chars=500)`의 기본값과 같다.
pub const MAX_CHARS: usize = 500;
/// 청크가 바뀔 때 앞 청크 마지막 문장을 이어 붙이는 상한. Python `overlap=50`과 같다.
pub const OVERLAP: usize = 50;

/// 문장 나누기. Python `_SENTENCE_END`와 같다 (마침표·물음표·느낌표 뒤 공백, 또는 줄바꿈).
/// Rust 정규식은 뒤돌아보기를 못 써서 글자로 직접 끊는다.
fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\n' || ch == '\r' {
            // 줄바꿈 묶음은 여기서 끊는다.
            while matches!(chars.peek(), Some('\n' | '\r')) {
                chars.next();
            }
            if !current.trim().is_empty() {
                out.push(current.trim().to_string());
            }
            current = String::new();
            continue;
        }
        current.push(ch);
        if matches!(ch, '.' | '?' | '!' | '。') {
            // 뒤에 공백이 오면 문장이 끝난다 (구두점은 앞 문장에 둔다).
            let mut saw_space = false;
            while let Some(&next) = chars.peek() {
                if next == '\n' || next == '\r' {
                    break;
                }
                if next.is_whitespace() {
                    saw_space = true;
                    chars.next();
                } else {
                    break;
                }
            }
            if saw_space {
                if !current.trim().is_empty() {
                    out.push(current.trim().to_string());
                }
                current = String::new();
            }
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

/// 문장 하나가 `max_chars`보다 길면 글자 수 기준으로 겹치게 자른다.
/// Python `_split_long`과 같다.
fn split_long(text: &str, max_chars: usize, overlap: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = (start + max_chars).min(chars.len());
        chunks.push(chars[start..end].iter().collect());
        if end >= chars.len() {
            break;
        }
        start += max_chars - overlap;
    }
    chunks
}

/// `" ".join(current + [s])`의 글자 수. Python 길이 재기와 같다.
fn joined_len(current: &[String], s: &str) -> usize {
    let sum: usize = current.iter().map(|x| x.chars().count()).sum();
    sum + s.chars().count() + current.len()
}

/// 문장 단위로 모아 `max_chars` 이하 청크를 만든다. Python `chunk_text`와 같다.
///
/// 청크가 바뀔 때 앞 청크의 마지막 문장을 `overlap` 글자 이하일 때만 다음 청크 앞에 붙여 문맥을 잇는다.
pub fn chunk_text(text: &str, max_chars: usize, overlap: usize) -> Result<Vec<String>, AppError> {
    if max_chars <= overlap {
        return Err(AppError::invalid_request(
            "max_chars는 overlap보다 커야 합니다.",
        ));
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(vec![]);
    }
    let mut sentences: Vec<String> = Vec::new();
    for s in split_sentences(trimmed) {
        if s.chars().count() > max_chars {
            sentences.extend(split_long(&s, max_chars, overlap));
        } else {
            sentences.push(s);
        }
    }
    let mut chunks: Vec<String> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for s in sentences {
        if !current.is_empty() && joined_len(&current, &s) > max_chars {
            chunks.push(current.join(" "));
            let tail = current.last().cloned().unwrap_or_default();
            let tail_len = tail.chars().count();
            let keep = !tail.is_empty()
                && tail_len <= overlap
                && tail_len + 1 + s.chars().count() <= max_chars;
            current = if keep { vec![tail] } else { Vec::new() };
        }
        current.push(s);
    }
    if !current.is_empty() {
        chunks.push(current.join(" "));
    }
    Ok(chunks)
}

#[cfg(test)]
mod tests {
    use super::chunk_text;

    /// Python `chunk_text` 출력과 대조한다 (실행으로 뽑은 값 고정).
    #[test]
    fn 자르기가_파이썬과_같다() {
        assert_eq!(
            chunk_text(
                "첫 문장이다. 두 번째 문장이다! 세 번째? 네 번째다.",
                500,
                50
            )
            .unwrap(),
            vec!["첫 문장이다. 두 번째 문장이다! 세 번째? 네 번째다."]
        );
        assert_eq!(
            chunk_text("가나 다라. 마바 사아. 자차 카타. 타파 하하.", 12, 4).unwrap(),
            vec!["가나 다라.", "마바 사아.", "자차 카타.", "타파 하하."]
        );
        // 긴 문장은 겹치게 자른다 (앞 공백 포함).
        assert_eq!(
            chunk_text("짧다. 이 문장은 열 글자가 넘는다.", 10, 3).unwrap(),
            vec!["짧다.", "이 문장은 열 글자", " 글자가 넘는다."]
        );
        assert_eq!(chunk_text("", 500, 50).unwrap(), Vec::<String>::new());
        assert_eq!(
            chunk_text("줄바꿈\n있다", 500, 50).unwrap(),
            vec!["줄바꿈 있다"]
        );
    }
}
