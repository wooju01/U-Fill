"""내 약·내 기록(날짜 목록, 날짜별 약·진료)."""

import re
from datetime import datetime, timedelta

from app.rules.chat_guard import drug_link
from app.schemas.chat import RecordSource
from app.services.chat_tools.base import ToolContext, ToolResult, loose_rules
from app.services.chat_tools.labels import narcotic_label

# 약마다 붙이는 효능 한 줄의 최대 길이 (약이 많아도 결과가 너무 길어지지 않게)
_EFFICACY_LIMIT = 60


# 효능을 식약처에서 찾을 때 전체 기다리는 시간 (약마다 동시에 부른다. 실측: 6개 2.1초)
_EFFICACY_WAIT_SECONDS = 8.0
_PAREN = re.compile(r"\s*\([^()]*\)")
_STRENGTH = re.compile(r"\s*\d+(?:\.\d+)?\s*(?:mg|밀리그람|밀리그램|그람|그램|g|mL|ml|밀리리터|mcg|마이크로그램|%)\s*$", re.I)


def _plain_name(name: str) -> str:
    """괄호 속(성분·규격)을 뺀 이름 ('타론캡슐(티로프라미드염산염)' → '타론캡슐').

    괄호가 겹쳐도 다 뗀다 ('스테린정(애엽95%에탄올연조엑스(20→1))' → '스테린정', 2026-12-17 실측: 한 겹만 떼서
    '스테린정(애엽…)'으로 찾아 효능을 못 찾음). 짝이 안 맞아 남은 괄호도 그 뒤를 뗀다.
    """
    text = name or ""
    while True:
        stripped = _PAREN.sub("", text)
        if stripped == text:
            break
        text = stripped
    return re.sub(r"\s*[()].*$", "", text).strip()


def _core_name(name: str) -> str:
    """찾기에 쓸 이름: 괄호와 끝의 함량을 뺀다 ('넥시메졸정20mg(…)' → '넥시메졸정')."""
    return _STRENGTH.sub("", _plain_name(name)).strip()


def _record_source(days: list[str], med_count: int) -> list[RecordSource]:
    """답 아래 근거 카드: 이 목록은 내 정보 기록에서 왔다 (2026-12-17 사용자 요청, 근거에 다른 도구의 약 하나만 보여 헷갈림)."""
    if not med_count:
        return []
    days = sorted(days)
    if not days:  # 조제일자 없는 직접 등록 약만 있을 때
        return [RecordSource(title="내 정보 · 내 약", detail=f"약 {med_count}개")]
    when = _pretty_day(days[0]).split(" (")[0] if len(days) == 1 else (
        f"{_pretty_day(days[0]).split(' (')[0]} ~ {_pretty_day(days[-1]).split(' (')[0]}")
    return [RecordSource(title="내 정보 · 약 받은 기록", detail=f"{when} · 약 받은 날 {len(days)}번 · 약 {med_count}개")]


def _short_item(line: str) -> str:
    """효능 한 항목을 짧게: 번호·'이 약은'·'다음 질환에 사용할 수 있다.'·괄호·'~에 사용합니다'를 뗀다."""
    line = re.sub(r"^\d+\s*[.)]\s*", "", line)
    line = re.sub(r"^주\s*효능\s*[·ㆍ]?\s*효과\s*", "", line)
    line = re.sub(r"^이\s*약은\s*", "", line)
    line = re.sub(r"^다음\s*질환에\s*(?:사용할\s*수\s*있다|사용한다|사용합니다)\.?\s*", "", line)
    line = re.sub(r"^다음\s*증상을\s*수반하는\s*", "", line)
    line = re.sub(r"^다음\s*(?:질환|증상)(?:에서의|에\s*의한|에\s*대한|의|에)\s*", "", line)
    line = _PAREN.sub("", line)
    if "(" in line:  # 닫히지 않은 괄호는 그 앞까지
        line = line[: line.index("(")]
    line = re.split(r"(?<=[.!?。])\s", line, maxsplit=1)[0]
    line = re.split(r"\s\d+\s*\)\s", line, maxsplit=1)[0]  # '뇌전증 1) 단독요법: …' → '뇌전증'
    line = re.sub(r"\s*(?:에|의)\s*(?:사용합니다|사용한다|사용됩니다|쓰입니다)\.?$", "", line)
    return re.sub(r"\s*:\s*", ": ", line).strip(" .,:")


def _short_efficacy(body: str) -> str:
    """설명서 효능 글을 한 줄로 짧게 (_short_item).

    항생제처럼 '○ 유효균종 …' 다음 '○ 적응증 - 중이염 …'으로 적힌 글은 적응증 줄들을 쓴다 (균 이름은 효능이 아님).
    (2026-12-17) 번호 항목이 여럿이면 앞 3개까지 잇고('위궤양, 위점막병변의 개선: 급성위염…'), ':'로 끝난 줄은 다음 줄과 잇는다
    ('…알레르기 비염의 완화: 코막힘, 재채기…'). 실측: 첫 항목만 남아 무코레바정이 '위궤양'으로만 보여 AI가 그날을 위궤양으로 말함.
    """
    lines = [ln.strip() for ln in (body or "").splitlines() if ln.strip()]
    for i, ln in enumerate(lines):
        if re.match(r"^○?\s*적응증", ln):
            rest = [re.sub(r"^○?\s*적응증\s*[-:]?\s*", "", ln)] + [x for x in lines[i + 1 :] if not x.startswith("○")]
            lines = [", ".join(re.sub(r"^-\s*", "", x) for x in rest if x)]
            break
    lines = [ln for ln in lines if not re.match(r"^○?\s*유효균종", ln)]
    joined: list[str] = []
    for ln in lines:  # ':'로 끝난 줄은 다음 줄과 잇는다
        if joined and joined[-1].endswith(":"):
            joined[-1] += " " + ln
        else:
            joined.append(ln)
    numbered = [ln for ln in joined if re.match(r"^\d+\s*[.)]", ln)]
    items = [_short_item(ln) for ln in (numbered[:3] if len(numbered) > 1 and joined[0] in numbered else joined[:1])]
    line = ", ".join(x for x in items if x)
    if len(line) > _EFFICACY_LIMIT:
        line = line[: _EFFICACY_LIMIT - 1].rsplit(" ", 1)[0].rstrip(",·:") + "…"
    return line


def _efficacies(
    ctx: ToolContext,
    meds: list,
    ids: dict[str, int] | None = None,
    narcotics: dict[str, str] | None = None,
) -> dict[str, str]:
    """약마다 효능 한 줄 (키 = 찾기 이름). 우리 약 데이터(약 번호 → 이름) → 없으면 식약처 설명서를 동시에 찾는다.

    실측: 심평원에서 가져온 약은 약 번호가 거의 없고 우리 약 데이터에도 없어(16개 중 1개) 효능이 하나만 붙었다.
    식약처에서 찾은 설명서는 채팅의 다른 식약처 결과처럼 응답 뒤 우리 약 데이터에 저장된다(다음부터는 DB).
    ids를 주면 우리 약 데이터에서 찾은 약 번호를 담는다 (목록의 약 이름 링크, 식약처에서 방금 찾은 약은 아직 번호가 없음).
    narcotics를 주면 마약류 구분(허가정보 '향정' 등)을 담는다 — 우리 약 데이터의 값 또는 방금 찾은 허가정보의 값.
    """
    out: dict[str, str] = {}
    repo = getattr(ctx, "drug_repo", None)
    missing: list[str] = []
    for med in meds:
        key = _core_name(_med_name(med))
        if not key or key in out or key in missing:
            continue
        body = ""
        try:
            drug_id = getattr(med, "drug_id", None)
            if drug_id is None and repo is not None and hasattr(repo, "search_drugs"):
                hit = next((d for d in repo.search_drugs("human", key) if _core_name(d.product_name) == key), None)
                drug_id = hit.id if hit else None
            if drug_id is not None and ids is not None:
                ids[key] = drug_id
            if drug_id is not None and repo is not None:
                detail = repo.get_drug(drug_id)
                if narcotics is not None and (kind := getattr(detail, "narcotic_kind", None)):
                    narcotics[key] = kind
                body = next((sec.body for sec in (detail.sections if detail else []) if sec.section_type == "효능"), "")
        except Exception:  # 효능은 덧붙이는 정보라 실패해도 약 목록은 그대로 보여 준다
            body = ""
        if body:
            out[key] = _short_efficacy(body)
        else:
            missing.append(key)
    label = getattr(ctx, "label", None)
    if missing and label is not None:
        from concurrent.futures import ThreadPoolExecutor, wait

        pool = ThreadPoolExecutor(max_workers=min(8, len(missing)))
        futures = {pool.submit(label.lookup, key, 1): key for key in missing}
        done, _ = wait(futures, timeout=_EFFICACY_WAIT_SECONDS)
        pool.shutdown(wait=False, cancel_futures=True)  # 늦은 조회는 기다리지 않는다
        for future in done:
            key = futures[future]
            try:
                labels = future.result()
            except Exception:
                continue
            hit = next((lb for lb in labels if _core_name(lb.product_name).startswith(key) or key.startswith(_core_name(lb.product_name))), None)
            if hit is not None and narcotics is not None and (kind := getattr(hit, "narcotic", None)):
                narcotics[key] = kind
            if hit is not None and hit.section("효능"):
                out[key] = _short_efficacy(hit.section("효능"))
                ctx.found_labels.append(hit)
    return out


def _efficacy_of(med, efficacies: dict[str, str]) -> str:
    return efficacies.get(_core_name(_med_name(med)), "")


def _with_efficacy(name: str, efficacy: str) -> str:
    # 효능 문장에 쉼표가 있어도(감기, 부비동염) 약 목록 쉼표와 섞이지 않게 괄호로 묶는다
    return f"{name} (효능: {efficacy})" if efficacy else name


def _marked(med, narcotics: dict[str, str] | None) -> str:
    """약 이름 + 마약류 표시 ('스틸녹스정 [마약류(향정신성의약품)]'). 마약류가 아니거나 모르면 이름만."""
    name = _plain_name(_med_name(med))
    label = narcotic_label((narcotics or {}).get(_core_name(_med_name(med))))
    return f"{name} [{label}]" if label else name


def _narcotic_summary(title: str, meds: list, narcotics: dict[str, str]) -> str:
    """'[지금 먹는 약 중 마약류 2개: 스틸녹스정(향정신성의약품), …]'. 없으면 빈 글.

    마약류인지와 개수만 코드가 센다(식약처 허가정보 값). 같이 먹을 때 위험한지는 AI가 판단한다.
    """
    found = {}
    for m in meds:
        label = narcotic_label(narcotics.get(_core_name(_med_name(m))))
        if label:
            found.setdefault(_plain_name(_med_name(m)), label.removeprefix("마약류"))
    if not found:
        return ""
    return f"[{title} 중 마약류 {len(found)}개: {', '.join(n + k for n, k in found.items())}]"


def _list_line(med, efficacies: dict[str, str], ids: dict[str, int] | None = None, narcotics: dict[str, str] | None = None) -> str:
    """답 아래에 붙일 약 한 줄: 괄호 속을 뺀 이름 + 효능 ('- 타론캡슐 — 급성 경련성 동통').

    우리 약 데이터의 번호를 알면 이름을 링크로 ('- **[타론캡슐](drug:12)**', 화면이 누르면 약 상세 창).
    """
    efficacy = _efficacy_of(med, efficacies)
    name = drug_link(_plain_name(_med_name(med)), (ids or {}).get(_core_name(_med_name(med))))
    if label := narcotic_label((narcotics or {}).get(_core_name(_med_name(med)))):
        name = f"{name} · {label}"
    return f"- **{name}**" + (f" — {efficacy}" if efficacy else "")


def _day_heading(day: str) -> str:
    # 화면은 markdown의 굵은 글씨·목록을 보여 준다 (코드가 만든 목록만 markdown, AI 글은 평문)
    return f"**{int(day[:4])}년 {int(day[4:6])}월 {int(day[6:8])}일에 받은 약**"


# 지난 약은 최근 조제일 몇 날짜까지만 넘긴다 (심평원 PDF를 넣으면 몇 년 치 처방이 쌓여 AI가 통째로 옮겨 적음)
_PAST_DATES_LIMIT = 3


def _med_name(med) -> str:
    """보여 줄 약 이름. 가져온 이름 끝의 규격 '타론캡슐(…)_(0.1g/1캡슐)'은 떼고 '타론캡슐(…)'로."""
    name = (med.drug_name or med.product_name or "").strip()
    # 규격(0.1g/1캡슐)은 뺀다: '어떤 약을 먹었나'에는 필요 없고, AI가 '0.65g → 650mg'처럼 바꿔 쓰면 숫자 검사에 막힌다
    return re.sub(r"\s*_\([^()]*\)$", "", name).replace("_", " ").strip()


def _remember_my_drugs(ctx: ToolContext, meds: list, ids: dict[str, int]) -> None:
    """보여 준 약을 ctx에 남긴다 (이름, 우리 약 번호). 같은 약은 한 번만."""
    seen: dict[str, int | None] = {}
    for m in meds:
        name = _plain_name(_med_name(m))
        if name and name not in seen:
            seen[name] = getattr(m, "drug_id", None) or ids.get(_core_name(_med_name(m)))
    ctx.my_drugs["items"] = list(seen.items())


def get_my_meds(ctx: ToolContext) -> ToolResult:
    """내가 등록한 복약 목록 (F01). 오늘 먹는 약과 지난 약(최근 조제일 순, 날짜별로 묶음)을 나눈다."""
    from app.services.summary import is_current  # 오늘 먹는 약 판단은 복용 요약(F12)과 같은 기준

    if not ctx.user_id:
        return ToolResult("- 로그인하지 않아 내 약 목록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 약을 등록하면 확인할 수 있어요.")
    meds = ctx.my_meds.list(ctx.user_id)
    if not meds:
        return ToolResult("- 등록된 약이 없습니다.")
    today = datetime.now().date()
    current = [m for m in meds if is_current(m, today)]
    past = [m for m in meds if not is_current(m, today) and _parse_day(m.dispense_date)]
    past_days = sorted({_parse_day(m.dispense_date) for m in past}, reverse=True)
    shown_past = [m for m in past if _parse_day(m.dispense_date) in past_days[:_PAST_DATES_LIMIT]]
    ids: dict[str, int] = {}
    narcotics: dict[str, str] = {}
    efficacies = _efficacies(ctx, current + shown_past, ids, narcotics)

    lines = [f"[지금 먹는 약 · {len(current)}개]"]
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
        lines.append(f"- {_with_efficacy(_marked(m, narcotics), _efficacy_of(m, efficacies))}" + (f" ({detail})" if detail else ""))
    if not current:
        lines.append("- 오늘이 복용 기간인 약은 없어요")
    elif summary := _narcotic_summary("지금 먹는 약", current, narcotics):
        lines.append(summary)

    # 답 아래에 규칙이 붙일 약 목록 (모델마다 다르게 옮겨 적지 않게: 괄호 속을 빼고 줄마다 약 하나 + 효능)
    listing = [f"**지금 먹는 약**\n" + "\n".join(_list_line(m, efficacies, ids, narcotics) for m in current)] if current else []
    if past:
        by_day: dict[str, list[str]] = {}
        for m in past:
            by_day.setdefault(_parse_day(m.dispense_date), []).append(_with_efficacy(_marked(m, narcotics), _efficacy_of(m, efficacies)))
        days = past_days
        # (2026-12-17) '최근 3일'을 AI가 '3일 이내'로 읽어 6월·4월 약을 '최근 3일 이내에 받은 약'이라고 답함 → 횟수로 적는다
        lines.append(f"[지난 약 · 약을 받은 날 {len(days)}번 중 가장 최근 {min(len(days), _PAST_DATES_LIMIT)}번]")
        for day in days[:_PAST_DATES_LIMIT]:
            lines.append(f"- {_pretty_day(day)} 조제: {' / '.join(by_day[day])}")
            listing.append(_day_heading(day) + "\n" + "\n".join(_list_line(m, efficacies, ids, narcotics) for m in past if _parse_day(m.dispense_date) == day))
        # (2026-12-18) 지난 약의 마약류도 센다 — 요약 줄이 지금 먹는 약에만 있어, 지금 먹는 약이 0개일 때
        # '내가 먹는 약 중 마약성 약물 있어?'에 AI가 지난 약의 마약류를 '복용 기록에 포함'으로 뭉뚱그림(실측 E4B)
        if summary := _narcotic_summary("지난 약(지금 먹는 약 아님)", shown_past, narcotics):
            lines.append(summary)
        if len(days) > _PAST_DATES_LIMIT:
            lines.append(f"- 그 전 {len(days) - _PAST_DATES_LIMIT}일치 기록은 '내 정보'에서 볼 수 있어요")
            listing.append(f"그 전 {len(days) - _PAST_DATES_LIMIT}일치 기록은 '내 정보'에서 볼 수 있어요.")
    shown = current + shown_past
    # 증상 도구가 '내 약 중 ○○' 질문에서 이 약들만 보게 (지금 먹는 약이 있으면 그것만, 없으면 보여 준 지난 약)
    _remember_my_drugs(ctx, current or shown_past, ids)
    return ToolResult(
        "\n".join(lines),
        appendix="\n\n".join(listing),
        record_names=tuple(dict.fromkeys(_plain_name(_med_name(m)) for m in shown)),
        record_sources=_record_source(sorted({d for m in shown if (d := _parse_day(m.dispense_date))}), len(shown)),
    )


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


# 날짜 없이 달만 말한 것 ('4월에 받은 약', '26년 4월') — 뒤에 '○일'이 붙으면 날짜라 뺀다
_MONTH_ONLY = re.compile(r"(?<!\d)(?:(\d{4}|\d{2})\s*년\s*)?(\d{1,2})\s*월(?!\s*\d{1,2}\s*일)")


def _month_days(text: str, days: list[str]) -> tuple[list[str], str]:
    """달만 말했으면 그 달에 기록이 있는 날들(최근 해, 최근 날 먼저)과 '2026년 4월' 표시. 없으면 ([], '').

    실측: '4월에 받은 약은 뭐뭐가잇어?'가 날짜로 읽히지 않아 약 이름 검색으로 가 '찾지 못했어요'.
    """
    match = _MONTH_ONLY.search(text or "")
    if not match or not 1 <= int(match.group(2)) <= 12:
        return [], ""
    month = f"{int(match.group(2)):02d}"
    year = match.group(1)
    if year:
        year = f"{int(year) + (2000 if len(year) == 2 else 0):04d}"
    in_month = sorted({d for d in days if d[4:6] == month and (not year or d[:4] == year)}, reverse=True)
    if not in_month:
        return [], f"{int(year)}년 {int(month)}월" if year else f"{int(month)}월"
    latest_year = in_month[0][:4]
    picked = [d for d in in_month if d[:4] == latest_year]
    return picked, f"{int(latest_year)}년 {int(month)}월"


# 날짜 목록에 보여 줄 최대 날짜 수
_RECORD_DATES_LIMIT = 30


def list_my_record_dates(ctx: ToolContext) -> ToolResult:
    """내 정보에 기록이 있는 날짜 목록 (약·진찰·메모). 날짜를 정해 기록을 볼 때 먼저 쓴다."""
    if not ctx.user_id:
        return ToolResult("- 로그인하지 않아 내 기록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 기록을 저장하면 확인할 수 있어요.")
    counts: dict[str, dict[str, int]] = {}

    def mark(day: str, kind: str) -> None:
        if not _parse_day(day):
            return
        slot = counts.setdefault(day, {"med": 0, "visit": 0, "memo": 0})
        slot[kind] += 1

    if ctx.my_meds is not None:
        for med in ctx.my_meds.list(ctx.user_id):
            mark(med.dispense_date, "med")
    if ctx.care_visits is not None:
        for visit in ctx.care_visits.list(ctx.user_id):
            mark(visit.visit_date, "visit")
    if ctx.date_memos is not None:
        for memo in ctx.date_memos.list(ctx.user_id):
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


def _med_record_line(med, efficacy: str = "", narcotics: dict[str, str] | None = None) -> str:
    """날짜별 조회에 보여 줄 약 한 줄."""
    name = _with_efficacy(_marked(med, narcotics), efficacy)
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


# 기간으로 물었을 때 보여 줄 최대 날짜 수 (약 목록은 코드가 붙이므로 넉넉히, 효능 조회·AI 자료가 너무 길어지지 않게)
_PERIOD_DAYS_LIMIT = 20

# 기간 (2026-12-17 사용자 결정): '작년·3년치'를 날짜로 바꾸는 건 AI가 하고(오늘 날짜는 계획 프롬프트에 있음),
# 코드는 AI가 검색어에 적은 기간만 읽는다. '2025-01-01~2025-12-31'·'20250101~20251231', 연도 '2025'·'2023~2026'
_DAY_TEXT = r"(\d{4})[-./]?(\d{1,2})[-./]?(\d{1,2})"
_PERIOD_DAYS = re.compile(rf"(?<!\d){_DAY_TEXT}\s*(?:~|부터|-{{1,2}}\s)\s*{_DAY_TEXT}(?!\d)")
_NOT_MONTH = r"(?!\d)(?!\s*년?\s*\d{1,2}\s*월)(?![./-]\d)"
_PERIOD_YEARS = re.compile(rf"(?<!\d)(20\d{{2}}){_NOT_MONTH}\s*년?\s*(?:~|부터|-)\s*(20\d{{2}}){_NOT_MONTH}")
_YEAR_ONLY = re.compile(rf"(?<![\d./-])(20\d{{2}}){_NOT_MONTH}")


def _parse_period(text: str) -> tuple[str, str] | None:
    """글에서 기간(시작, 끝 YYYYMMDD)을 읽는다. 날짜 하나·달만 말한 것은 기간이 아니다."""
    text = text or ""
    match = _PERIOD_DAYS.search(text)
    if match:
        g = match.groups()
        start = _parse_day(f"{g[0]}{int(g[1]):02d}{int(g[2]):02d}")
        end = _parse_day(f"{g[3]}{int(g[4]):02d}{int(g[5]):02d}")
        if start and end:
            return (start, end) if start <= end else (end, start)
    match = _PERIOD_YEARS.search(text)
    if match:
        first, last = sorted((match.group(1), match.group(2)))
        return f"{first}0101", f"{last}1231"
    years = _YEAR_ONLY.findall(text)
    if len(years) == 1:
        return f"{years[0]}0101", f"{years[0]}1231"
    return None


# 날짜를 말하지 않았을 때 보여 줄 최근 날짜 수
_RECENT_DAYS = 3

# 한 번에 불러올 최대 날짜 수 (검색어 40자 안에 넉넉히 들어간다)
_RECORD_DATES_QUERY_LIMIT = 10


def get_my_records_by_dates(ctx: ToolContext, period: tuple[str, str] | None = None) -> ToolResult:
    """고른 날짜(YYYYMMDD)의 복약·진찰·메모. 날짜 목록은 '내 기록 날짜 목록'으로 먼저 확인한다.

    period(시작, 끝 YYYYMMDD)를 주면 그 기간에 약을 받거나 진찰한 날을 모두 보여 준다(최대 _PERIOD_DAYS_LIMIT번).
    """
    if not ctx.user_id:
        return ToolResult("- 로그인하지 않아 내 기록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 기록을 저장하면 확인할 수 있어요.")
    meds = ctx.my_meds.list(ctx.user_id) if ctx.my_meds is not None else []
    visits = ctx.care_visits.list(ctx.user_id) if ctx.care_visits is not None else []
    memos = ctx.date_memos.list(ctx.user_id) if ctx.date_memos is not None else []
    note = ""
    limit = _RECORD_DATES_QUERY_LIMIT
    if period is not None:
        start, end = period
        label = f"{_pretty_day(start).split(' (')[0]}부터 {_pretty_day(end).split(' (')[0]}까지"
        in_period = sorted({d for d in (
            [_parse_day(m.dispense_date) for m in meds] + [_parse_day(v.visit_date) for v in visits]
        ) if d and start <= d <= end}, reverse=True)
        if not in_period:
            return ToolResult(f"- {label}({start}~{end})에는 내 정보에 저장된 약·진찰 기록이 없어요.")
        dates, limit = in_period, _PERIOD_DAYS_LIMIT
        note = f"({label}({start}~{end}) 기록이 있는 날 {len(in_period)}번"
        note += f" 중 가장 최근 {limit}번, 나머지는 '내 정보'에서 볼 수 있어요)\n" if len(in_period) > limit else ")\n"
    else:
        dates = _parse_dates(ctx.search_text) or _parse_dates(f"{ctx.question} {ctx.last_question}")
    if not dates:
        # 달만 말했으면('4월에 받은 약') 그 달에 기록이 있는 날들
        record_days = [d for d in (
            [_parse_day(m.dispense_date) for m in meds] + [_parse_day(v.visit_date) for v in visits]
        ) if d]
        month_days, month_label = _month_days(f"{ctx.search_text} {ctx.last_question or ctx.question}", record_days)
        if month_days:
            dates = month_days
            note = f"({month_label}에 기록이 있는 날 {len(month_days)}일)\n"
        elif month_label:
            return ToolResult(f"- {month_label}에는 내 정보에 저장된 약·진찰 기록이 없어요.")
    if not dates:
        # 날짜를 말하지 않았으면('언제 먹은 약이야?') 약을 받은 가장 최근 날짜를 보여 준다
        # (실측: AI가 검색어에 날짜를 적지 않아 빈 결과 → 답을 만들지 못함)
        days = sorted({d for m in meds if (d := _parse_day(m.dispense_date))}, reverse=True)
        if not days:
            return ToolResult("")
        dates = days[:_RECENT_DAYS]
        note = f"(날짜를 말하지 않아 약을 받은 가장 최근 {len(dates)}번을 보여 줘요)\n"
    dates = dates[:limit]
    shown = [m for m in meds if m.dispense_date in dates]
    ids: dict[str, int] = {}
    narcotics: dict[str, str] = {}
    efficacies = _efficacies(ctx, shown, ids, narcotics)
    # 약을 물었으면('먹은 약 종류') 진찰·메모는 넘기지 않는다 — 진찰·기록·병원을 물었거나 약 이야기가 없을 때만
    # (실측 LFM3: '내가 먹은 약 종류좀'에 '진찰 내용 양방: 상세불명 기원의 위장염…'을 옮겨 적음)
    asked = ctx.last_question or ctx.question or ""
    with_visits = bool(_ASKS_VISITS.search(asked)) or "약" not in asked
    blocks, listing = [], []
    for day in dates:
        day_meds = [m for m in meds if m.dispense_date == day]
        lines = [_med_record_line(m, _efficacy_of(m, efficacies), narcotics) for m in day_meds]
        if with_visits:
            lines += [_visit_record_line(v) for v in visits if v.visit_date == day]
            lines += [f"- 메모: {memo.text}" for memo in memos if memo.memo_date == day and memo.text]
        blocks.append(f"[{_pretty_day(day)}]\n" + ("\n".join(lines) if lines else "- 기록 없음"))
        if day_meds:
            listing.append(_day_heading(day) + "\n" + "\n".join(_list_line(m, efficacies, ids, narcotics) for m in day_meds))
    if summary := _narcotic_summary("이 기록의 약", shown, narcotics):
        blocks.append(summary)
    _remember_my_drugs(ctx, shown, ids)
    return ToolResult(
        note + "\n".join(blocks),
        appendix="\n\n".join(listing),
        record_names=tuple(dict.fromkeys(_plain_name(_med_name(m)) for m in shown)),
        record_sources=_record_source(sorted({m.dispense_date for m in shown}), len(shown)),
    )


# 실험(experiment/one-record-tool): 내 정보 도구 셋을 하나로 합친다. AI는 '내 이야기인가'만 고르고,
# 무엇을 보여 줄지(날짜별·날짜 목록·지금 먹는 약)는 질문을 보고 코드가 정한다 (작은 모델이 셋 중에서 헷갈려 단계가 늘었음)
_ASKS_DATES = re.compile(r"언제|날짜|며칠|기간")
_ASKS_VISITS = re.compile(r"진찰|진료|병원|메모|기록|내역")
_ASKS_RECENT = re.compile(r"최근|지난|받은|받았|처방|먹었|먹은|복용했|복용한")
_ASKS_NOW = re.compile(r"지금|현재|요즘|오늘")


def get_my_records(ctx: ToolContext) -> ToolResult:
    """내 약·내 기록: 날짜를 말했으면 그날 기록, '언제'를 물으면 날짜 목록, 진찰·기록을 물으면 최근 기록, 아니면 내 약 목록."""
    text = f"{ctx.search_text} {ctx.question} {ctx.last_question}"
    # 기간('2025-01-01~2025-12-31', '2025')은 날짜 하나보다 먼저 본다 — AI 검색어 먼저, 없으면 질문
    period = _parse_period(ctx.search_text) or _parse_period(ctx.last_question or ctx.question or "")
    # (실험 모드, 2026-12-18) '총·전체·지금까지'는 AI가 검색어에 '전체'로 적는다 → 기록 전체
    if period is None and loose_rules() and re.search(r"전체|지금까지", ctx.search_text or ""):
        period = ("19000101", datetime.now().strftime("%Y%m%d"))
    if period is not None:
        return get_my_records_by_dates(ctx, period)
    if _parse_dates(text) or _MONTH_ONLY.search(ctx.last_question or ctx.question or ""):
        return get_my_records_by_dates(ctx)
    asked = ctx.last_question or ctx.question
    if _ASKS_DATES.search(asked):
        return list_my_record_dates(ctx)
    # '최근에 먹은 약'은 약을 받은 최근 날짜의 기록(1회·1일·일수까지), '지금 먹는 약'·'내 약'은 내 약 목록
    # '오늘 말고 내가 복용했던 약'의 '오늘'은 지금 먹는 약을 묻는 말이 아니다
    now = _ASKS_NOW.search(re.sub(r"(?:오늘|지금)\s*(?:말고|빼고|아니고|이\s*아니라)", "", asked))
    if _ASKS_VISITS.search(asked) or (_ASKS_RECENT.search(asked) and not now):
        if loose_rules():
            # (실험 모드, 2026-12-18) 날짜를 말하지 않으면 최근 3번이 아니라 최근 1년을 보여 준다 —
            # '내가 먹었던 감기약 뭐 있었어?'가 최근 3번에 없는 감기약을 놓침. 감기약인지는 AI가 효능을 보고 고른다 (사용자 결정)
            today = datetime.now()
            year = get_my_records_by_dates(ctx, ((today - timedelta(days=365)).strftime("%Y%m%d"), today.strftime("%Y%m%d")))
            if year.observation.startswith("- ") and "기록이 없어요" in year.observation:
                # 최근 1년에 기록이 없으면 그 전 기록이라도 보여 준다 (이 도구는 한 질문에 한 번만 불려 AI가 다시 찾을 수 없음)
                return get_my_records_by_dates(ctx, ("19000101", today.strftime("%Y%m%d")))
            return year
        return get_my_records_by_dates(ctx)
    return get_my_meds(ctx)
