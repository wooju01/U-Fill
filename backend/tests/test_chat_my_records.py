"""내 정보 날짜 목록·날짜별 조회 도구. 모델이 날짜를 고르고 그날 약·진찰·메모를 불러온다."""

from datetime import datetime, timezone

from app.repositories.care_visits import InMemoryCareVisitsRepository
from app.repositories.date_memos import InMemoryDateMemosRepository
from app.repositories.medications import InMemoryMedicationsRepository
from app.schemas.care_visits import CareVisit
from app.schemas.date_memos import DateMemo
from app.schemas.medications import Medication
from app.services.chat import _ONCE_TOOLS
from app.services.chat_tools import (
    DB_TOOLS,
    TOOLS,
    ToolContext,
    get_my_records_by_dates,
    list_my_record_dates,
)


def _now():
    return datetime.now(timezone.utc)


def _med(med_id, profile, day, name="무코스타정", **over):
    base = {
        "id": med_id, "profile_id": profile, "drug_id": None, "origin": "외래",
        "drug_name": name, "time_slots": [], "memo": None,
        "dispense_date": day, "prescriber": "하늘병원", "dispenser": "하늘후문약국",
        "product_name": name, "efficacy_class": "", "ingredient_text": "",
        "item_code": "", "unit": "", "dose_once": "1", "doses_daily": "2",
        "days_total": "7", "row_hash": f"hash-m-{med_id}", "created_at": _now(),
    }
    base.update(over)
    return Medication(**base)


def _visit(visit_id, profile, day, disease="발바닥근막섬유종증", **over):
    base = {
        "id": visit_id, "profile_id": profile, "visit_date": day,
        "institution": "하늘병원", "department": "재활의학과", "visit_type": "외래",
        "disease_code": "M722", "disease_name": disease, "visit_days": "1",
        "total_cost": "39,790", "benefit_amount": "23,890", "self_cost": "15,900",
        "row_hash": f"hash-v-{visit_id}", "created_at": _now(),
    }
    base.update(over)
    return CareVisit(**base)


def _memo(memo_id, profile, day, text="다음에 재진"):
    return DateMemo(id=memo_id, profile_id=profile, memo_date=day, text=text, created_at=_now())


def _ctx(lookup="1", search_text="", question=""):
    meds = InMemoryMedicationsRepository([
        _med(1, "1", "20260725"),
        _med(2, "1", "20260725", name="에어탈정"),
        _med(3, "1", "20260720", name="에어탈정"),
        _med(4, "other", "20260725"),
    ])
    visits = InMemoryCareVisitsRepository([
        _visit(1, "1", "20260725"),
        _visit(2, "other", "20260725"),
    ])
    memos = InMemoryDateMemosRepository([_memo(1, "1", "20260720")])
    return ToolContext(
        retriever=None, web=None, label=None, client=None, my_meds=meds,
        care_visits=visits, date_memos=memos, profile_id=lookup,
        search_text=search_text, query_vector=[], question=question, last_question=question,
    )


def test_lists_dates_desc_with_counts():
    body = list_my_record_dates(_ctx()).observation
    assert body.startswith("[내 기록 날짜]")
    assert "- 2026년 7월 25일 (20260725): 약 2개 · 진찰 1개" in body
    assert "- 2026년 7월 20일 (20260720): 약 1개 · 메모 있음" in body
    assert body.index("20260725") < body.index("20260720")
    # 남의 기록은 안 섞인다
    assert "약 3개" not in body


def test_lists_dates_empty_and_login():
    assert "없습니다" in list_my_record_dates(_ctx(lookup="empty")).observation
    assert "로그인" in list_my_record_dates(_ctx(lookup="")).observation
    assert "로그인" in get_my_records_by_dates(_ctx(lookup="", search_text="20260725")).observation


def test_records_by_plain_date():
    body = get_my_records_by_dates(_ctx(search_text="20260725")).observation
    assert "(20260725)]" in body
    assert "- 약: 무코스타정" in body and "- 약: 에어탈정" in body
    assert "- 진찰: 발바닥근막섬유종증" in body
    assert "20260720" not in body


def test_records_by_dash_and_korean_dates():
    assert "(20260725)]" in get_my_records_by_dates(_ctx(search_text="2026-07-25")).observation
    assert "(20260725)]" in get_my_records_by_dates(_ctx(search_text="2026년 7월 25일")).observation
    # 없는 날짜는 없는 대로 말한다
    assert "- 기록 없음" in get_my_records_by_dates(_ctx(search_text="20260726")).observation
    # 날짜가 없으면 약을 받은 최근 날짜를 보여 준다 ('언제 먹은 약이야?')
    body = get_my_records_by_dates(_ctx(search_text="타이레놀")).observation
    assert body.startswith("(날짜를 말하지 않아") and "(20260725)]" in body
    # 말도 안 되는 날짜는 날짜로 보지 않는다 (날짜가 없을 때처럼 최근 날짜를 보여 줌)
    assert get_my_records_by_dates(_ctx(search_text="2026-13-40")).observation.startswith("(날짜를 말하지 않아")


def test_records_include_memo_and_several_dates():
    body = get_my_records_by_dates(_ctx(search_text="20260720 20260725")).observation
    assert "- 메모: 다음에 재진" in body
    assert "(20260720)]" in body and "(20260725)]" in body


def test_tools_registered_with_db_lock_and_once():
    assert TOOLS["list_my_record_dates"].label == "내 기록 날짜 목록"
    assert TOOLS["get_my_records_by_dates"].label == "날짜별 내 기록 조회"
    assert {"list_my_record_dates", "get_my_records_by_dates"} <= DB_TOOLS
    assert "list_my_record_dates" in _ONCE_TOOLS
    assert "get_my_records_by_dates" not in _ONCE_TOOLS


def test_record_dates_pass_number_check():
    """AI가 '7월 25일'로 써도 숫자 검사가 문장을 빼지 않는다 (근거에 8자리만 있으면 2026·7·25가 다 걸렸음)."""
    from app.rules.chat_guard import ungrounded_numbers

    body = list_my_record_dates(_ctx()).observation
    assert ungrounded_numbers("가장 최근 기록은 2026년 7월 25일이에요. 약 2개를 받았어요.", body) == ()


def test_my_meds_splits_current_and_past():
    """내 약 도구: 오늘 먹는 약과 지난 약(날짜별로 묶음, 최근 3일)을 나누고 날짜를 읽는 모양으로 적는다."""
    from datetime import date, timedelta
    from types import SimpleNamespace

    from app.services.chat_tools import get_my_meds

    today = date.today()

    def med(name, day, days="", slots=()):
        return SimpleNamespace(drug_name=name, product_name="", dispense_date=day, days_total=days,
                               time_slots=list(slots), memo=None, dose_once="", doses_daily="")

    recent = (today - timedelta(days=1)).strftime("%Y%m%d")
    meds = [
        med("타론캡슐(티로프라미드염산염)_(0.1g/1캡슐)", recent, "7"),
        med("직접약", "", "", ["아침"]),
    ] + [med(f"옛약{i}", f"2020010{i}", "3") for i in range(1, 6)]
    repo = SimpleNamespace(list=lambda _pid: meds)
    body = get_my_meds(SimpleNamespace(profile_id="1", my_meds=repo)).observation
    assert body.startswith("[지금 먹는 약] 2개")
    assert "타론캡슐(티로프라미드염산염) 0.1g/1캡슐" in body and "_(" not in body
    assert "- 2020년 1월 5일 (20200105) 조제: 옛약5" in body
    assert "옛약1" not in body and "그 전 2일치" in body


def test_copied_record_lines_are_dropped():
    from app.rules.chat_guard import strip_tool_echo

    assert strip_tool_echo("타론캡슐_(0.1g/1캡슐): 조제일 20260613 무코레바정: 조제일 20260613") == ""
    assert strip_tool_echo("- 2026년 6월 13일 (20260613) 조제: 타론캡슐") == ""
    assert strip_tool_echo("6월 13일에 받은 약은 타론캡슐이에요.") != ""


def test_record_hints():
    """'지금 먹는 약'·날짜를 적은 질문은 내 정보 도구를 힌트로 준다."""
    from app.services.chat.plan import keyword_hints

    assert keyword_hints("지금 먹는 약은 뭐야?") == ["get_my_meds"]
    assert keyword_hints("2026년 6월 13일에 복용한거 약 목록 알려줘")[0] == "get_my_records_by_dates"
    assert keyword_hints("타이레놀 부작용 알려줘") == []


def test_my_meds_adds_efficacy_from_our_db():
    """내 약에 약 번호가 있으면 우리 약 데이터의 효능 첫 문장을 붙인다 (DB만, 식약처는 부르지 않음)."""
    from types import SimpleNamespace

    from app.services.chat_tools import get_my_meds

    section = SimpleNamespace(section_type="효능", body="이 약은 위장운동조절에 사용합니다. 두 번째 문장.")
    drugs = SimpleNamespace(get_drug=lambda i: SimpleNamespace(sections=[section]) if i == 7 else None)
    meds = [
        SimpleNamespace(drug_name="타론캡슐", product_name="", dispense_date="", days_total="", time_slots=[],
                        memo=None, dose_once="", doses_daily="", drug_id=7),
        SimpleNamespace(drug_name="직접약", product_name="", dispense_date="", days_total="", time_slots=[],
                        memo=None, dose_once="", doses_daily="", drug_id=None),
    ]
    ctx = SimpleNamespace(profile_id="1", my_meds=SimpleNamespace(list=lambda _p: meds), drug_repo=drugs)
    body = get_my_meds(ctx).observation
    assert "- 타론캡슐 — 효능: 위장운동조절에 사용합니다." in body
    assert "두 번째" not in body and "- 직접약" in body and "직접약 — 효능" not in body


def test_short_and_yearless_dates():
    """'26년 6월 13일'·연도 없는 '6월 13일'도 날짜로 읽고, 근거에 그 날이 있으면 숫자 검사를 통과한다."""
    from datetime import date

    from app.rules.chat_guard import ungrounded_numbers
    from app.services.chat_tools.records import _parse_dates

    assert _parse_dates("26년 6월 13일에 받은 약") == ["20260613"]
    md = _parse_dates("1월 1일 약")[0]
    assert md.endswith("0101") and int(md[:4]) <= date.today().year
    ctx = "[2026년 6월 13일 (20260613)]\n- 약: 타론캡슐 (1일 3회 7일분)"
    assert ungrounded_numbers("26년 6월 13일에 받은 약은 타론캡슐이에요.", ctx) == ()
    assert ungrounded_numbers("26년 6월 14일에 받았어요.", ctx) == ("26", "14")
    assert ungrounded_numbers("1일 5회 드세요.", ctx) == ("5",)



def test_stray_asterisks_are_removed():
    """기울임 '*…*'과 짝을 잃은 별표를 지운다 (굵은 글씨·목록 정리는 그대로)."""
    from app.rules.chat_guard import flatten_markdown

    assert flatten_markdown("*설명서에는 약 이름이 적혀 있어요.* 타론캡슐이에요.") == "설명서에는 약 이름이 적혀 있어요. 타론캡슐이에요."
    assert flatten_markdown("**타론캡슐**은 위장약이에요.") == "타론캡슐은 위장약이에요."
    assert flatten_markdown("* 타론캡슐\n* 무코레바정") == "타론캡슐 무코레바정"
