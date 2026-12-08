"""약 정보 본문을 검색용 청크로 자르는 자리."""


def chunk_text(text: str, max_chars: int = 500, overlap: int = 50) -> list[str]:
    """글자 수 기준으로 겹치게 자른다. (추후 문장 단위 분할로 교체)"""
    if max_chars <= overlap:
        raise ValueError("max_chars는 overlap보다 커야 합니다.")
    text = text.strip()
    if not text:
        return []
    chunks, start = [], 0
    while start < len(text):
        chunks.append(text[start : start + max_chars])
        if start + max_chars >= len(text):
            break
        start += max_chars - overlap
    return chunks
