"""내 약·내 기록(날짜 목록, 날짜별 약·진료)."""

import re
from datetime import datetime

from app.services.chat_tools.base import ToolContext, ToolResult

def get_my_meds(ctx: ToolContext) -> ToolResult:
    """내가 등록한 복약 목록 (F01)."""
    if not ctx.profile_id:
        return ToolResult("- 로그인하지 않아 내 약 목록을 볼 수 없습니다. 로그인한 뒤 '내 약 목록'에 약을 등록하면 확인할 수 있어요.")
    meds = ctx.my_meds.list(ctx.profile_id)
    if not meds:
        return ToolResult("- 등록된 약이 없습니다.")
    lines = [
        f"- {m.drug_name}: {', '.join(m.time_slots) or (f'조제일 {m.dispense_date}' if m.dispense_date else '복용 시간 미등록')}"
        + (f" (메모: {m.memo})" if m.memo else "")
        for m in meds
    ]
    return ToolResult("[내 복약 목록]\n" + "\n".join(lines))


# 날짜는 YYYYMMDD 8자리 실제 날짜만 받는다
_DAY_RE = re.compile(r"^\d{8}$")


def _parse_day(digits: str) -> str | None:
    """숫자만 남겨 YYYYMMDD 실제 날짜면 돌려준다. 아니면 None."""
    digits = "".join(ch for ch in (digits or "") if ch.isdigit())
    if not _DAY_RE.match(digits):
        return None
    try:
        datetime(int(digits[:4]), int(digits[4:6]), int(digits[6:8]))
    except ValueError:
        return None
    return digits


# 검색어에서 날짜를 찾는 모양 (20260725, 2026-07-25, 2026년 7월 25일)
_DATE_PATTERNS = (
    re.compile(r"(\d{4})\s*년\s*(\d{1,2})\s*월\s*(\d{1,2})\s*일"),
    re.compile(r"(\d{4})[-./](\d{1,2})[-./](\d{1,2})"),
    re.compile(r"(?<!\d)(\d{8})(?!\d)"),
)


def _parse_dates(text: str, limit: int = 10) -> list[str]:
    """글에서 날짜(YYYYMMDD)를 순서대로 뽑는다. 실제 달력에 있는 날짜만, 최대 limit개."""
    found: list[str] = []
    for pattern in _DATE_PATTERNS:
        for match in pattern.finditer(text or ""):
            groups = match.groups()
            digits = groups[0] if len(groups) == 1 else f"{int(groups[0]):04d}{int(groups[1]):02d}{int(groups[2]):02d}"
            day = _parse_day(digits)
            if day is not None and day not in found:
                found.append(day)
            if len(found) >= limit:
                return found
    return found


# 날짜 목록에 보여 줄 최대 날짜 수
_RECORD_DATES_LIMIT = 30


def list_my_record_dates(ctx: ToolContext) -> ToolResult:
    """내 정보에 기록이 있는 날짜 목록 (약·진찰·메모). 날짜를 정해 기록을 볼 때 먼저 쓴다."""
    if not ctx.profile_id:
        return ToolResult("- 로그인하지 않아 내 기록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 기록을 저장하면 확인할 수 있어요.")
    counts: dict[str, dict[str, int]] = {}

    def mark(day: str, kind: str) -> None:
        if not _parse_day(day):
            return
        slot = counts.setdefault(day, {"med": 0, "visit": 0, "memo": 0})
        slot[kind] += 1

    if ctx.my_meds is not None:
        for med in ctx.my_meds.list(ctx.profile_id):
            mark(med.dispense_date, "med")
    if ctx.care_visits is not None:
        for visit in ctx.care_visits.list(ctx.profile_id):
            mark(visit.visit_date, "visit")
    if ctx.date_memos is not None:
        for memo in ctx.date_memos.list(ctx.profile_id):
            mark(memo.memo_date, "memo")
    if not counts:
        return ToolResult("- 내 정보에 저장된 기록이 없습니다.")
    days = sorted(counts, reverse=True)
    lines = []
    for day in days[:_RECORD_DATES_LIMIT]:
        slot = counts[day]
        parts = []
        if slot["med"]:
            parts.append(f"약 {slot['med']}개")
        if slot["visit"]:
            parts.append(f"진찰 {slot['visit']}개")
        if slot["memo"]:
            parts.append("메모 있음")
        lines.append(f"- {day}: {' · '.join(parts)}")
    if len(days) > _RECORD_DATES_LIMIT:
        lines.append(f"- 그 외 {len(days) - _RECORD_DATES_LIMIT}개 날짜")
    return ToolResult("[내 기록 날짜]\n" + "\n".join(lines))


def _med_record_line(med) -> str:
    """날짜별 조회에 보여 줄 약 한 줄."""
    name = med.drug_name or med.product_name
    info = " ".join(
        part
        for part in [
            f"1회 {med.dose_once}" if med.dose_once else "",
            f"1일 {med.doses_daily}회" if med.doses_daily else "",
            f"{med.days_total}일분" if med.days_total else "",
            "→".join(p for p in [med.prescriber, med.dispenser] if p),
        ]
        if part
    )
    return f"- 약: {name}" + (f" ({info})" if info else "")


def _visit_record_line(visit) -> str:
    """날짜별 조회에 보여 줄 진찰 한 줄."""
    where = " ".join(p for p in [visit.institution, visit.department, visit.visit_type] if p)
    return f"- 진찰: {visit.disease_name or '상병명 없음'}" + (f" ({where})" if where else "")


# 한 번에 불러올 최대 날짜 수 (검색어 40자 안에 넉넉히 들어간다)
_RECORD_DATES_QUERY_LIMIT = 10


def get_my_records_by_dates(ctx: ToolContext) -> ToolResult:
    """고른 날짜(YYYYMMDD)의 복약·진찰·메모. 날짜 목록은 '내 기록 날짜 목록'으로 먼저 확인한다."""
    if not ctx.profile_id:
        return ToolResult("- 로그인하지 않아 내 기록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 기록을 저장하면 확인할 수 있어요.")
    dates = _parse_dates(ctx.search_text) or _parse_dates(f"{ctx.question} {ctx.last_question}")
    if not dates:
        return ToolResult("")
    meds = ctx.my_meds.list(ctx.profile_id) if ctx.my_meds is not None else []
    visits = ctx.care_visits.list(ctx.profile_id) if ctx.care_visits is not None else []
    memos = ctx.date_memos.list(ctx.profile_id) if ctx.date_memos is not None else []
    blocks = []
    for day in dates[:_RECORD_DATES_QUERY_LIMIT]:
        lines = [_med_record_line(m) for m in meds if m.dispense_date == day]
        lines += [_visit_record_line(v) for v in visits if v.visit_date == day]
        lines += [f"- 메모: {memo.text}" for memo in memos if memo.memo_date == day and memo.text]
        blocks.append(f"[{day}]\n" + ("\n".join(lines) if lines else "- 기록 없음"))
    return ToolResult("\n".join(blocks))
