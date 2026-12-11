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
    assert "- 20260725: 약 2개 · 진찰 1개" in body
    assert "- 20260720: 약 1개 · 메모 있음" in body
    assert body.index("20260725") < body.index("20260720")
    # 남의 기록은 안 섞인다
    assert "약 3개" not in body


def test_lists_dates_empty_and_login():
    assert "없습니다" in list_my_record_dates(_ctx(lookup="empty")).observation
    assert "로그인" in list_my_record_dates(_ctx(lookup="")).observation
    assert "로그인" in get_my_records_by_dates(_ctx(lookup="", search_text="20260725")).observation


def test_records_by_plain_date():
    body = get_my_records_by_dates(_ctx(search_text="20260725")).observation
    assert "[20260725]" in body
    assert "- 약: 무코스타정" in body and "- 약: 에어탈정" in body
    assert "- 진찰: 발바닥근막섬유종증" in body
    assert "20260720" not in body


def test_records_by_dash_and_korean_dates():
    assert "[20260725]" in get_my_records_by_dates(_ctx(search_text="2026-07-25")).observation
    assert "[20260725]" in get_my_records_by_dates(_ctx(search_text="2026년 7월 25일")).observation
    # 없는 날짜는 없는 대로 말한다
    assert "- 기록 없음" in get_my_records_by_dates(_ctx(search_text="20260726")).observation
    # 날짜가 없으면 빈 결과 (에이전트가 다음 자료로 간다)
    assert get_my_records_by_dates(_ctx(search_text="타이레놀")).observation == ""
    # 말도 안 되는 날짜는 고르지 않는다
    assert get_my_records_by_dates(_ctx(search_text="2026-13-40")).observation == ""


def test_records_include_memo_and_several_dates():
    body = get_my_records_by_dates(_ctx(search_text="20260720 20260725")).observation
    assert "- 메모: 다음에 재진" in body
    assert "[20260720]" in body and "[20260725]" in body


def test_tools_registered_with_db_lock_and_once():
    assert TOOLS["list_my_record_dates"].label == "내 기록 날짜 목록"
    assert TOOLS["get_my_records_by_dates"].label == "날짜별 내 기록 조회"
    assert {"list_my_record_dates", "get_my_records_by_dates"} <= DB_TOOLS
    assert "list_my_record_dates" in _ONCE_TOOLS
    assert "get_my_records_by_dates" not in _ONCE_TOOLS
