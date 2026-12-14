"""내 약·내 기록(날짜 목록, 날짜별 약·진료)."""

import re
from datetime import datetime

from app.services.chat_tools.base import ToolContext, ToolResult

# 약마다 붙이는 효능 한 줄의 최대 길이 (약이 많아도 결과가 너무 길어지지 않게)
_EFFICACY_LIMIT = 60


def _efficacy(ctx: ToolContext, med, cache: dict[int, str]) -> str:
    """내 약의 효능 한 줄 (우리 약 데이터의 '효능' 항목 첫 문장). 약 번호가 없거나 효능이 없으면 빈 문자열.

    내 약은 등록할 때 우리 약 데이터 번호(drug_id)를 잡아 두므로 DB만 본다 (식약처는 부르지 않음 — 약이 많으면 몇 분 걸림).
    """
    drug_id = getattr(med, "drug_id", None)
    repo = getattr(ctx, "drug_repo", None)
    if drug_id is None or repo is None:
        return ""
    if drug_id not in cache:
        try:
            detail = repo.get_drug(drug_id)
        except Exception:  # 효능은 덧붙이는 정보라 실패해도 약 목록은 그대로 보여 준다
            detail = None
        body = next((sec.body for sec in (detail.sections if detail else []) if sec.section_type == "효능"), "")
        first = re.split(r"(?<=[.!?。])\s+|\n", body.strip(), maxsplit=1)[0].strip()
        first = re.sub(r"^이\s*약은\s*", "", first)
        if len(first) > _EFFICACY_LIMIT:
            first = first[: _EFFICACY_LIMIT - 1].rsplit(" ", 1)[0] + "…"
        cache[drug_id] = first
    return cache[drug_id]


def _with_efficacy(name: str, efficacy: str) -> str:
    return f"{name} — 효능: {efficacy}" if efficacy else name


# 지난 약은 최근 조제일 몇 날짜까지만 넘긴다 (심평원 PDF를 넣으면 몇 년 치 처방이 쌓여 AI가 통째로 옮겨 적음)
_PAST_DATES_LIMIT = 3


def _med_name(med) -> str:
    """보여 줄 약 이름. 가져온 이름의 규격 표기 '타론캡슐(…)_(0.1g/1캡슐)'은 '타론캡슐(…) 0.1g/1캡슐'로."""
    name = (med.drug_name or med.product_name or "").strip()
    return re.sub(r"_\(([^()]*)\)$", r" \1", name).replace("_", " ").strip()


def get_my_meds(ctx: ToolContext) -> ToolResult:
    """내가 등록한 복약 목록 (F01). 오늘 먹는 약과 지난 약(최근 조제일 순, 날짜별로 묶음)을 나눈다."""
    from app.services.summary import is_current  # 오늘 먹는 약 판단은 복용 요약(F12)과 같은 기준

    if not ctx.profile_id:
        return ToolResult("- 로그인하지 않아 내 약 목록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 약을 등록하면 확인할 수 있어요.")
    meds = ctx.my_meds.list(ctx.profile_id)
    if not meds:
        return ToolResult("- 등록된 약이 없습니다.")
    today = datetime.now().date()
    cache: dict[int, str] = {}
    current = [m for m in meds if is_current(m, today)]
    past = [m for m in meds if not is_current(m, today) and _parse_day(m.dispense_date)]

    lines = [f"[지금 먹는 약] {len(current)}개"]
    for m in current:
        day = _parse_day(m.dispense_date)
        detail = " · ".join(
            part
            for part in [
                ", ".join(m.time_slots),
                f"{_pretty_day(day)} 조제" if day else "",
                f"1회 {m.dose_once}" if getattr(m, "dose_once", "") else "",
                f"1일 {m.doses_daily}회" if getattr(m, "doses_daily", "") else "",
                f"{m.days_total}일분" if m.days_total else "",
                f"메모: {m.memo}" if m.memo else "",
            ]
            if part
        )
        lines.append(f"- {_with_efficacy(_med_name(m), _efficacy(ctx, m, cache))}" + (f" ({detail})" if detail else ""))
    if not current:
        lines.append("- 없음 (오늘이 복용 기간인 약이 없어요)")

    if past:
        by_day: dict[str, list[str]] = {}
        for m in past:
            by_day.setdefault(_parse_day(m.dispense_date), []).append(_with_efficacy(_med_name(m), _efficacy(ctx, m, cache)))
        days = sorted(by_day, reverse=True)
        lines.append(f"[지난 약] 조제일 {len(days)}일, 최근 {min(len(days), _PAST_DATES_LIMIT)}일만")
        for day in days[:_PAST_DATES_LIMIT]:
            lines.append(f"- {_pretty_day(day)} 조제: {', '.join(by_day[day])}")
        if len(days) > _PAST_DATES_LIMIT:
            lines.append(f"- 그 전 {len(days) - _PAST_DATES_LIMIT}일치 기록은 '내 정보'에서 볼 수 있어요")
    return ToolResult("\n".join(lines))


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


def _pretty_day(day: str) -> str:
    """YYYYMMDD → '2026년 12월 10일 (20261210)'.

    AI는 답에 '12월 10일'처럼 쓰는데, 근거에 '20261210'만 있으면 숫자 검사(근거에 없는 숫자 차단)가
    2026·12·10을 모두 근거 없는 숫자로 보고 문장을 뺀다. 그래서 읽는 모양을 함께 적는다.
    다음 단계 검색어로 쓰도록 8자리도 남긴다.
    """
    return f"{int(day[:4])}년 {int(day[4:6])}월 {int(day[6:8])}일 ({day})"


# 검색어에서 날짜를 찾는 모양 (20260725, 2026-07-25, 2026년 7월 25일, 26년 7월 25일)
_DATE_PATTERNS = (
    re.compile(r"(?<!\d)(\d{4}|\d{2})\s*년\s*(\d{1,2})\s*월\s*(\d{1,2})\s*일"),
    re.compile(r"(?<!\d)(\d{4})[-./](\d{1,2})[-./](\d{1,2})"),
    re.compile(r"(?<!\d)(\d{8})(?!\d)"),
)
# 연도 없이 '6월 13일'만 쓴 날짜 (위 모양에 걸린 자리는 빼고 찾는다)
_MONTH_DAY = re.compile(r"(?<!\d)(\d{1,2})\s*월\s*(\d{1,2})\s*일")


def _parse_dates(text: str, limit: int = 10) -> list[str]:
    """글에서 날짜(YYYYMMDD)를 순서대로 뽑는다. 실제 달력에 있는 날짜만, 최대 limit개.

    두 자리 연도('26년')는 2000년대로, 연도가 없으면('6월 13일') 올해(아직 안 온 날이면 작년)로 본다.
    """
    text = text or ""
    found: list[str] = []
    rest = text
    for pattern in _DATE_PATTERNS:
        for match in pattern.finditer(text):
            groups = match.groups()
            if len(groups) == 1:
                digits = groups[0]
            else:
                year = int(groups[0]) + (2000 if len(groups[0]) == 2 else 0)
                digits = f"{year:04d}{int(groups[1]):02d}{int(groups[2]):02d}"
            day = _parse_day(digits)
            if day is not None and day not in found:
                found.append(day)
            rest = rest.replace(match.group(0), " ")
            if len(found) >= limit:
                return found
    today = datetime.now().date()
    for match in _MONTH_DAY.finditer(rest):
        month, dd = int(match.group(1)), int(match.group(2))
        for year in (today.year, today.year - 1):
            day = _parse_day(f"{year:04d}{month:02d}{dd:02d}")
            if day is not None and datetime.strptime(day, "%Y%m%d").date() <= today:
                if day not in found:
                    found.append(day)
                break
        if len(found) >= limit:
            break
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
        # 약이 없는 날도 적는다 (실측: 진찰만 있는 4월 17일을 AI가 '약을 받으셨던 날'로 말함)
        parts.append(f"약 {slot['med']}개" if slot["med"] else "약 없음")
        if slot["visit"]:
            parts.append(f"진찰 {slot['visit']}개")
        if slot["memo"]:
            parts.append("메모 있음")
        lines.append(f"- {_pretty_day(day)}: {' · '.join(parts)}")
    if len(days) > _RECORD_DATES_LIMIT:
        lines.append(f"- 그 외 {len(days) - _RECORD_DATES_LIMIT}개 날짜")
    return ToolResult("[내 기록 날짜]\n" + "\n".join(lines))


def _med_record_line(med, efficacy: str = "") -> str:
    """날짜별 조회에 보여 줄 약 한 줄."""
    name = _with_efficacy(_med_name(med), efficacy)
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


# 날짜를 말하지 않았을 때 보여 줄 최근 날짜 수
_RECENT_DAYS = 2

# 한 번에 불러올 최대 날짜 수 (검색어 40자 안에 넉넉히 들어간다)
_RECORD_DATES_QUERY_LIMIT = 10


def get_my_records_by_dates(ctx: ToolContext) -> ToolResult:
    """고른 날짜(YYYYMMDD)의 복약·진찰·메모. 날짜 목록은 '내 기록 날짜 목록'으로 먼저 확인한다."""
    if not ctx.profile_id:
        return ToolResult("- 로그인하지 않아 내 기록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 기록을 저장하면 확인할 수 있어요.")
    meds = ctx.my_meds.list(ctx.profile_id) if ctx.my_meds is not None else []
    visits = ctx.care_visits.list(ctx.profile_id) if ctx.care_visits is not None else []
    memos = ctx.date_memos.list(ctx.profile_id) if ctx.date_memos is not None else []
    dates = _parse_dates(ctx.search_text) or _parse_dates(f"{ctx.question} {ctx.last_question}")
    note = ""
    if not dates:
        # 날짜를 말하지 않았으면('언제 먹은 약이야?') 약을 받은 가장 최근 날짜를 보여 준다
        # (실측: AI가 검색어에 날짜를 적지 않아 빈 결과 → 답을 만들지 못함)
        days = sorted({d for m in meds if (d := _parse_day(m.dispense_date))}, reverse=True)
        if not days:
            return ToolResult("")
        dates = days[:_RECENT_DAYS]
        note = f"(날짜를 말하지 않아 약을 받은 최근 {len(dates)}일을 보여 줘요)\n"
    cache: dict[int, str] = {}
    blocks = []
    for day in dates[:_RECORD_DATES_QUERY_LIMIT]:
        lines = [_med_record_line(m, _efficacy(ctx, m, cache)) for m in meds if m.dispense_date == day]
        lines += [_visit_record_line(v) for v in visits if v.visit_date == day]
        lines += [f"- 메모: {memo.text}" for memo in memos if memo.memo_date == day and memo.text]
        blocks.append(f"[{_pretty_day(day)}]\n" + ("\n".join(lines) if lines else "- 기록 없음"))
    return ToolResult(note + "\n".join(blocks))
