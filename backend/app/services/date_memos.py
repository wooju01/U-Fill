"""일자별 메모. 날짜 카드 맨 위에 붙는다. 빈 글로 저장하면 지운다."""

import re
import threading
from datetime import datetime, timezone

from app.core.exceptions import AppError
from app.repositories.date_memos import DateMemosRepository
from app.schemas.date_memos import DateMemo, DateMemoListResponse, DateMemoResponse

# 같은 날짜에 두 번 쓰기가 겹치지 않게 묶는다
_memo_lock = threading.Lock()

_DATE_RE = re.compile(r"^\d{8}$")


def _clean_date(memo_date: str) -> str:
    """YYYYMMDD 8자리만 받는다."""
    digits = "".join(ch for ch in (memo_date or "") if ch.isdigit())
    if not _DATE_RE.match(digits):
        raise AppError("INVALID_REQUEST", "날짜는 YYYYMMDD 8자리여야 합니다.", 422)
    y, m, d = int(digits[:4]), int(digits[4:6]), int(digits[6:8])
    try:
        datetime(y, m, d)
    except ValueError:
        raise AppError("INVALID_REQUEST", "없는 날짜입니다.", 422)
    return digits


def list_date_memos(repo: DateMemosRepository, profile_id: str) -> DateMemoListResponse:
    """저장된 일자별 메모를 그대로 돌려준다."""
    return DateMemoListResponse(profile_id=profile_id, items=repo.list(profile_id))


def upsert_date_memo(
    repo: DateMemosRepository, profile_id: str, memo_date: str, text: str
) -> DateMemoResponse:
    """일자별 메모를 쓴다. 빈 글이면 지운다."""
    day = _clean_date(memo_date)
    body = (text or "").strip()
    if len(body) > 500:
        raise AppError("INVALID_REQUEST", "메모는 500자까지 쓸 수 있습니다.", 422)
    with _memo_lock:
        if not body:
            repo.delete(profile_id, day)
            return DateMemoResponse(item=None)
        old = repo.get(profile_id, day)
        memo = DateMemo(
            id=old.id if old else 0,
            profile_id=profile_id,
            memo_date=day,
            text=body,
            created_at=old.created_at if old else datetime.now(timezone.utc),
        )
        return DateMemoResponse(item=repo.upsert(memo))
