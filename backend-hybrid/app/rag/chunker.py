"""약 정보 본문을 검색용 청크로 자른다."""

import re

# 문장 끝: 마침표·물음표·느낌표 뒤 공백, 또는 줄바꿈
_SENTENCE_END = re.compile(r"(?<=[.?!。])\s+|\n+")


def _split_long(text: str, max_chars: int, overlap: int) -> list[str]:
    """문장 하나가 max_chars보다 길면 글자 수 기준으로 겹치게 자른다."""
    chunks, start = [], 0
    while start < len(text):
        chunks.append(text[start : start + max_chars])
        if start + max_chars >= len(text):
            break
        start += max_chars - overlap
    return chunks


def chunk_text(text: str, max_chars: int = 500, overlap: int = 50) -> list[str]:
    """문장 단위로 모아 max_chars 이하 청크를 만든다.

    청크가 바뀔 때 앞 청크의 마지막 문장을 overlap 글자 이하일 때만 다음 청크 앞에 붙여 문맥을 잇는다.
    """
    if max_chars <= overlap:
        raise ValueError("max_chars는 overlap보다 커야 합니다.")
    text = text.strip()
    if not text:
        return []

    sentences: list[str] = []
    for s in _SENTENCE_END.split(text):
        s = s.strip()
        if s:
            sentences.extend(_split_long(s, max_chars, overlap) if len(s) > max_chars else [s])

    chunks: list[str] = []
    current: list[str] = []
    for s in sentences:
        if current and len(" ".join(current + [s])) > max_chars:
            chunks.append(" ".join(current))
            tail = current[-1]
            current = [tail] if len(tail) <= overlap and len(tail) + len(s) + 1 <= max_chars else []
        current.append(s)
    if current:
        chunks.append(" ".join(current))
    return chunks
