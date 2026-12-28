//! 약 정보 → 청크 → 임베딩. Python `rag/indexer.py`의 Rust 대응이다.
//!
//! DB 저장은 호출하는 쪽이 맡는다. 청크 담는 그릇(`ChunkVector`)은
//! `repositories::drugs`에 이미 있어 재사용한다 (중복 정의 금지).

use std::collections::HashSet;

use crate::{
    errors::AppError, providers::embedding::Embedding, rag::chunker,
    repositories::drugs::ChunkVector, schemas::drugs::DrugSection,
};

/// 임베딩할 문장. Python `embedding_input`과 같다.
/// 제품명과 항목 이름을 앞에 붙여 '타이레놀 부작용' 같은 질문도 잘 맞게 한다.
pub fn embedding_input(product_name: &str, section_type: &str, body: &str) -> String {
    format!("{product_name} · {section_type}: {body}")
}

/// 약 하나의 항목들을 청크로 자르고 임베딩한다. Python `build_chunk_vectors`와 같다.
/// `skip_types` 항목은 저장만 하고 임베딩하지 않는다.
pub async fn build_chunk_vectors(
    product_name: &str,
    sections: &[DrugSection],
    embedder: &Embedding,
    skip_types: &HashSet<String>,
) -> Result<Vec<ChunkVector>, AppError> {
    let mut items: Vec<(usize, String, String)> = Vec::new();
    for (i, s) in sections.iter().enumerate() {
        if skip_types.contains(s.section_type.as_str()) {
            continue;
        }
        for c in chunker::chunk_text(&s.body, chunker::MAX_CHARS, chunker::OVERLAP)? {
            items.push((i, s.section_type.clone(), c));
        }
    }
    if items.is_empty() {
        return Ok(vec![]);
    }
    let texts: Vec<String> = items
        .iter()
        .map(|(_, section_type, body)| embedding_input(product_name, section_type, body))
        .collect();
    let vectors = embedder.embed(&texts).await?;
    Ok(items
        .into_iter()
        .zip(vectors)
        .map(
            |((section_index, section_type, body), embedding)| ChunkVector {
                section_index,
                section_type,
                body,
                embedding,
            },
        )
        .collect())
}

#[cfg(test)]
mod tests {
    use super::embedding_input;

    /// Python `embedding_input`과 같은 `"제품명 · 항목: 본문"` 형식이다.
    #[test]
    fn 입력_형식이_파이썬과_같다() {
        assert_eq!(
            embedding_input("타이레놀정", "효능", "열을 내린다."),
            "타이레놀정 · 효능: 열을 내린다."
        );
    }
}
