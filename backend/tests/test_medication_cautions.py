"""내 정보 '복용 주의': 하루 용량·투여기간·마약류·중복·병용금기 판정과 API."""

import time
from datetime import UTC, date, datetime, timedelta

import httpx
import pytest

from app.core.exceptions import AppError
from app.dependencies import caution_prefetch_dep, medications_repo_dep
from app.main import app
from app.providers.drug_safety.mfds import MfdsDrugSafety, parse_limits, parse_strengths, pick_by_name
from app.providers.drug_safety.mock import MockDrugSafety
from app.providers.public_data.mock import MockPublicDataClient
from app.repositories.drug_safety import InMemoryDrugSafetyLookups
from app.repositories.medications import InMemoryMedicationsRepository
from app.rules.intake_limits import (
    Dose,
    Limit,
    MedUse,
    Strength,
    arrange,
    daily_strengths,
    find_long_use,
    find_over_dose,
    parse_dose,
    parse_max_qty,
    route_of_product,
)
from app.schemas.medications import Medication
from app.services import medication_cautions as service
from app.services.drug_safety_store import FACT, FRESH, LIMITS, MAX_TRIES, StoredDrugSafety
from tests.conftest import assert_ok

TODAY = date(2026, 12, 17)
FIRST = TODAY - timedelta(days=29)
TABLET = ((1.0, "정"),)


def use(name, start, days, strengths, amount=1.0, times=3.0, unit="정"):
    return MedUse(name, name, start, days, Dose(amount, unit, times), tuple(strengths))


# ---------- 자료 읽기 ----------


def test_parse_strengths_layers_and_anhydrous():
    """두 층 정제는 총량을 이어받고, '무수물로서' 양도 읽는다 (실측 모양)."""
    two = parse_strengths(
        "총량 : 1정 (약 787.95 밀리그램) 중|성분명 : 아세트아미노펜|분량 : 325.00|단위 : 밀리그램|규격 : USP|성분정보 : ;"
        "총량 : |성분명 : 아세트아미노펜|분량 : 325.00|단위 : 밀리그램|규격 : USP|성분정보 :",
        "[M040353]아세트아미노펜|[M040353]아세트아미노펜",
    )
    day = daily_strengths(two, Dose(1, "정", 3))
    assert [(s.name, s.amount_mg, s.code) for s in day] == [("아세트아미노펜", 1950.0, "M040353")]

    one = parse_strengths(
        "총량 : 1정260밀리그램|성분명 : 록소프로펜나트륨수화물|분량 : 68.1|단위 : 밀리그램|규격 : JP|성분정보 : 무수물로서 60mg",
        "[M222839]록소프로펜나트륨수화물",
    )
    assert (one[0].as_name, one[0].as_mg, one[0].pers) == ("무수물", 60.0, ((1.0, "정"),))


def test_syrup_uses_one_package_only():
    """포장마다 되풀이해 적은 시럽은 한 번만 센다."""
    found = parse_strengths(
        "총량 : 이 약 100mL 중|성분명 : 가|분량 : 50|단위 : 밀리그램;총량 : 이 약 20mL 중-1포|성분명 : 가|분량 : 10|단위 : 밀리그램", ""
    )
    assert daily_strengths(found, Dose(20, "mL", 3))[0].amount_mg == pytest.approx(30)
    assert daily_strengths(found, Dose(1, "포", 3))[0].amount_mg == pytest.approx(30)
    assert daily_strengths(found, Dose(1, "정", 3)) == []


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("졸피뎀타르타르산염 10밀리그램", ((("졸피뎀타르타르산염", 10.0),), "")),
        ("450밀리그램", ((("성분", 450.0),), "")),
        ("시메티딘 2.4그램", ((("시메티딘", 2400.0),), "")),
        ("(고령자)멕사졸람 1.5밀리그램", ((("멕사졸람", 1.5),), "고령자")),
        ("아세트아미노펜 2,600밀리그램/트라마돌염산염 300밀리그램", ((("아세트아미노펜", 2600.0), ("트라마돌염산염", 300.0)), "")),
        ("(비고 참고)밀리그램", None),
        ("둘라글루타이드 주1회 1.5밀리그램", None),
        ("(비고 참고)아이.유", None),
    ],
)
def test_parse_max_qty(text, expected):
    assert parse_max_qty(text, "성분") == expected


def test_parse_dose_from_import_and_memo():
    assert parse_dose("0.5", "3", "1정", "", 0) == Dose(0.5, "정", 3)
    assert parse_dose("1", "3", "20mL/포", "", 0) == Dose(20, "mL", 3)
    assert parse_dose("", "", "", "1회 2캡슐, 식후 30분", 3) == Dose(2, "캡슐", 3)
    # 모르면 짐작하지 않는다
    assert parse_dose("1", "1", "100mL/병", "", 0) is None
    assert parse_dose("", "", "", "", 3) is None


def test_route_of_product():
    assert route_of_product("졸피드정10밀리그램(졸피뎀)") == "oral"
    assert route_of_product("아세타펜주") == "injection"
    assert route_of_product("오스템클로르헥시딘액0.12%") == "external"
    assert route_of_product("히아레인점안액0.1") == "external"


def test_pick_by_name_never_guesses():
    def item(name, seq, narcotic=None):
        return {"ITEM_NAME": name, "ITEM_SEQ": seq, "CANCEL_NAME": "정상", "NARCOTIC_KIND_CODE": narcotic}

    two = [item("졸피드정10밀리그램(졸피뎀)", "1", "향정"), item("졸피드정5밀리그램(졸피뎀)", "2", "향정")]
    assert pick_by_name(two, "졸피드정10mg").item_code == "1"
    vague = pick_by_name(two, "졸피드정")
    assert (vague.narcotic, vague.strength_unknown) == ("향정", True)
    assert pick_by_name([item("코푸시럽에스", "3")], "코푸시럽") is None


def test_parse_limits_skips_deleted_and_unreadable():
    row = {"INGR_NAME": "가", "MIX_TYPE": "단일", "ORI_INGR": "[M1]가/[M2]가염", "FORM_NAME": "정제", "DEL_YN": "정상"}
    limits = parse_limits(
        [{**row, "MAX_QTY": "가 10밀리그램"}, {**row, "MAX_QTY": "가 5밀리그램", "DEL_YN": "삭제"}, {**row, "MAX_QTY": None}],
        [{**row, "MAX_DOSAGE_TERM": "7일"}, {**row, "MAX_DOSAGE_TERM": "무배란증:12일, 난포과자극유도:20일"}],
    )
    assert [(x.parts, x.days) for x in limits] == [((("가", 10.0),), 0), ((), 7)]
    assert limits[0].codes == {"M1", "M2"}


# ---------- 하루 용량 ----------

APAP = Limit("아세트아미노펜", frozenset({"M1"}), parts=(("아세트아미노펜", 4000.0),))


def apap(mg):
    return Strength("아세트아미노펜", mg, TABLET, "M1")


def test_over_dose_sums_same_day_only():
    a = use("가정", date(2026, 12, 1), 5, [apap(650)], 2)  # 하루 3,900mg
    b = use("나정", date(2026, 12, 5), 3, [apap(500)], 1)  # 하루 1,500mg, 12/5만 겹침
    hit = find_over_dose([a, b], [APAP], FIRST, TODAY).hits
    assert [(h.total_mg, h.drugs, h.first, h.last) for h in hit] == [
        (5400.0, ("가정", "나정"), date(2026, 12, 5), date(2026, 12, 5))
    ]
    apart = use("나정", date(2026, 12, 6), 3, [apap(500)], 1)
    assert find_over_dose([a, apart], [APAP], FIRST, TODAY).hits == []


def test_exact_limit_is_not_over():
    assert find_over_dose([use("가정", TODAY, 1, [apap(500)], 2, 4)], [APAP], FIRST, TODAY).hits == []


def test_salt_difference_is_not_called_over():
    """록소프로펜: 수화물 204.3mg은 무수물 180mg(기준 그대로). 표기를 견줄 수 없으면 '확인 못 함'."""
    limit = Limit("록소프로펜", frozenset({"M9"}), form="정제", parts=(("록소프로펜나트륨", 180.0),))
    known = Strength("록소프로펜나트륨수화물", 68.1, TABLET, "M9", "무수물", 60.0)
    result = find_over_dose([use("록정", TODAY, 1, [known])], [limit], FIRST, TODAY)
    assert (result.hits, result.unsure) == ([], [])
    unknown = Strength("록소프로펜나트륨수화물", 68.1, TABLET, "M9")
    result = find_over_dose([use("록정", TODAY, 1, [unknown])], [limit], FIRST, TODAY)
    assert (result.hits, result.unsure) == ([], ["록정"])
    assert len(find_over_dose([use("록정", TODAY, 1, [unknown], 2)], [limit], FIRST, TODAY).hits) == 1


def test_form_specific_limit():
    """졸피뎀 정제 10mg, 서방정 12.5mg. 주사 기준은 먹는 약에 쓰지 않는다."""
    limits = [
        Limit("졸피뎀", frozenset({"M5"}), form="나정/필름코팅정", parts=(("졸피뎀", 10.0),)),
        Limit("졸피뎀", frozenset({"M5"}), form="서방성필름코팅정", parts=(("졸피뎀", 12.5),)),
    ]
    s = Strength("졸피뎀", 12.5, TABLET, "M5")
    assert find_over_dose([use("스틸녹스씨알정12.5밀리그램", TODAY, 1, [s], 1, 1)], limits, FIRST, TODAY).hits == []
    assert len(find_over_dose([use("졸피드정", TODAY, 1, [s], 1, 1)], limits, FIRST, TODAY).hits) == 1
    shot = Limit("가", frozenset({"M6"}), form="용액주사제", parts=(("가", 1.0),))
    result = find_over_dose([use("가정", TODAY, 1, [Strength("가", 5, TABLET, "M6")])], [shot], FIRST, TODAY)
    assert (result.hits, result.covered) == ([], set())


def test_combination_product_limit():
    """아세트아미노펜+트라마돌 복합제는 아세트아미노펜 2,600mg 기준."""
    combo = Limit(
        "아세트아미노펜", frozenset({"M1", "M7"}), 2, "정제", (("아세트아미노펜", 2600.0), ("트라마돌염산염", 300.0))
    )
    pill = [apap(325), Strength("트라마돌염산염", 37.5, TABLET, "M7")]
    hits = find_over_dose([use("복합정", TODAY, 1, pill, 3, 3)], [APAP, combo], FIRST, TODAY).hits
    assert {(h.ingredient, h.total_mg, h.limit_mg) for h in hits} == {
        ("아세트아미노펜", 2925.0, 2600.0), ("트라마돌", 337.5, 300.0)
    }


# ---------- 복용 기간 ----------

SLEEP = Limit("졸피뎀", frozenset({"M5"}), form="정제", days=28)
ZOLPIDEM = [Strength("졸피뎀", 10, TABLET, "M5")]


def test_long_use_joins_refills_and_breaks_on_gap():
    a = use("졸피드정", date(2026, 11, 1), 20, ZOLPIDEM)
    b = use("졸피드정", date(2026, 11, 21), 10, ZOLPIDEM)
    hits, covered = find_long_use([a, b], [SLEEP], FIRST, TODAY)
    assert [(h.days, h.limit_days, h.first) for h in hits] == [(30, 28, date(2026, 11, 1))]
    assert covered == {"졸피드정"}
    gap = use("졸피드정", date(2026, 11, 23), 10, ZOLPIDEM)
    assert find_long_use([a, gap], [SLEEP], FIRST, TODAY)[0] == []
    old = use("졸피드정", date(2026, 1, 1), 60, ZOLPIDEM)  # 한 달보다 전에 끝남
    assert find_long_use([old], [SLEEP], FIRST, TODAY)[0] == []


def test_arrange_duplicate_and_early_refill():
    first = use("가정", date(2026, 12, 1), 7, [apap(500)])
    twice = use("가정", date(2026, 12, 1), 5, [apap(500)])
    early = use("가정", date(2026, 12, 6), 7, [apap(500)])  # 이틀 일찍 다시 받음
    assert [(u.start, u.end) for u in arrange([first, twice, early])] == [
        (date(2026, 12, 1), date(2026, 12, 7)), (date(2026, 12, 8), date(2026, 12, 14))
    ]
    really = use("가정", date(2026, 12, 2), 7, [apap(500)])  # 많이 겹치면 겹친 그대로
    assert [u.start for u in arrange([first, really])] == [date(2026, 12, 1), date(2026, 12, 2)]


# ---------- 서비스·API ----------


def med(id_, name, start, days, **kw):
    given = {"dose_once": "1", "doses_daily": "3", "unit": "1정", **kw}
    return Medication(
        id=id_, user_id="1", drug_name=name, dispense_date=start, days_total=str(days), created_at=datetime(2026, 1, 1), **given
    )


def check(meds, fn=service.check_medications, safety=None):
    return fn(InMemoryMedicationsRepository(meds), MockPublicDataClient(), safety or MockDrugSafety(), "1", TODAY)


def test_service_reports_each_caution():
    body = check([
        med(1, "해열진통정 500mg (예시)", "20261210", 5, dose_once="3"),
        med(2, "종합감기시럽 (예시)", "20261212", 5, unit="10mL/포"),
        med(3, "수면정 (예시)", "20261118", 30, doses_daily="1"),
    ])
    found = {c.type: c for c in body.cautions}
    assert set(found) == {"over_dose", "long_use", "narcotic", "same_ingredient"}
    assert found["over_dose"].basis == "하루 5,460mg · 기준 4,000mg"
    assert found["over_dose"].cases[0].first_date == date(2026, 12, 12)
    assert found["long_use"].basis == "이어서 30일 · 기준 28일"
    assert "향정신성의약품" in found["narcotic"].title
    assert body.med_count == 3


def test_service_old_and_unknown_medicine():
    body = check([
        med(1, "수면정 (예시)", "20260101", 10),  # 한 달보다 전
        med(2, "없는약정", "20261215", 3),
        med(3, "소염진통정 (예시)", "20261215", 3),
        med(4, "해열진통정 500mg (예시)", "20261215", 3, dose_once="", unit=""),
    ])
    assert body.cautions == []
    assert body.no_limit == ["소염진통정 (예시)"]
    assert {u.name: u.reason for u in body.unchecked} == {
        "없는약정": service.NOT_FOUND, "해열진통정 500mg (예시)": service.NO_DOSE
    }


def test_service_lookup_failure_is_not_safe():
    class Broken(MockDrugSafety):
        def find(self, *args):
            raise AppError("PUBLIC_API_ERROR", "식약처 조회 실패", 502)

    body = check([med(1, "수면정 (예시)", "20261215", 3)], safety=Broken())
    assert [u.reason for u in body.unchecked] == [service.LOOKUP_FAILED]


def test_combinations_only_same_day():
    pair = [med(1, "항응고정 (예시)", "20261201", 5), med(2, "소염진통정 (예시)", "20261205", 3)]
    body = check(pair, service.check_combinations)
    assert [(c.type, c.cases[0].first_date, c.cases[0].last_date) for c in body.cautions] == [
        ("taboo", date(2026, 12, 5), date(2026, 12, 5))
    ]
    # 다른 약이 끼어 묶음이 달라져도 겹친 날 전체를 보여 준다
    pair[1].dispense_date = "20261203"
    body = check([*pair, med(3, "수면정 (예시)", "20261205", 1)], service.check_combinations)
    assert (body.cautions[0].cases[0].first_date, body.cautions[0].cases[0].last_date) == (date(2026, 12, 3), date(2026, 12, 5))
    pair[1].dispense_date = "20261206"
    assert check(pair, service.check_combinations).cautions == []


def test_combinations_group_duplicates():
    body = check(
        [med(1, "해열진통정 500mg (예시)", "20261210", 5), med(2, "종합감기시럽 (예시)", "20261212", 5)], service.check_combinations
    )
    assert [c.type for c in body.cautions] == ["same_efficacy"]


def test_api(client, auth_headers):
    repo = InMemoryMedicationsRepository()
    app.dependency_overrides[medications_repo_dep] = lambda: repo
    for path in ("/api/v1/medications/cautions", "/api/v1/medications/cautions/combinations"):
        body = assert_ok(client.get(path, headers=auth_headers))
        assert (body["med_count"], body["cautions"]) == (0, [])
        assert client.get(path).status_code == 401


# ---------- 식약처 조회 ----------


def make_mfds(handler):
    return MfdsDrugSafety("https://x/permit", "SECRET", "https://x/ingr", "SECRET", None, 1, httpx.MockTransport(handler))


def test_find_by_insurance_code_then_name():
    asked = []

    def handler(request):
        params = dict(request.url.params)
        asked.append({k for k in params if k in ("edi_code", "item_seq", "item_name")})
        items = [{"ITEM_SEQ": "9", "ITEM_NAME": "가정(성분)", "CANCEL_NAME": "정상"}] if "item_name" in params else []
        return httpx.Response(200, json={"header": {"resultCode": "00"}, "body": {"items": items}})

    assert make_mfds(handler).find("123456789", "", "가정").item_code == "9"
    assert asked == [{"edi_code"}, {"item_name"}]


def test_error_hides_key():
    with pytest.raises(AppError) as error:
        make_mfds(lambda request: httpx.Response(403)).find("123456789", "", "가정")
    assert "SECRET" not in str(error.value) and error.value.__cause__ is None
    assert "403" in error.value.message


# ---------- 약 등록 때 받아 DB에 남기기 ----------


class Counting(MockDrugSafety):
    """부른 횟수를 세고, fail이면 실패한다."""

    def __init__(self, fail=False):
        self.asked, self.fail = [], fail

    def find(self, *args):
        self.asked.append(args)
        if self.fail:
            raise AppError("PUBLIC_API_ERROR", "식약처 조회 실패", 502)
        return super().find(*args)


def settle(safety):
    """뒤에서 받는 일이 끝날 때까지."""
    end = time.monotonic() + 5
    while safety._working:
        assert time.monotonic() < end
        time.sleep(0.005)


def test_store_pending_then_same_result():
    meds = [
        med(1, "해열진통정 500mg (예시)", "20261210", 5, dose_once="3"),
        med(2, "종합감기시럽 (예시)", "20261212", 5, unit="10mL/포"),
        med(3, "없는약정", "20261215", 3),
    ]
    inner, rows = Counting(), InMemoryDrugSafetyLookups()
    safety = StoredDrugSafety(inner, rows)
    first = check(meds, safety=safety)
    assert set(first.pending) == {m.drug_name or m.product_name for m in meds} and first.unchecked == []
    settle(safety)
    asked = len(inner.asked)
    # 같은 결과가 나오고, 병용금기·효능군도 이어서 받아 두었다. 서버를 다시 켜도(새 저장소 감싸개) 다시 부르지 않는다
    again = StoredDrugSafety(inner, rows)
    for fn in (service.check_medications, service.check_combinations):
        assert check(meds, fn, safety).model_dump() == check(meds, fn).model_dump()
        assert check(meds[:2], fn, again).model_dump() == check(meds[:2], fn).model_dump()
    assert len(inner.asked) == asked == 3
    # 못 찾은 이름은 사용자가 적은 글자일 수 있어 DB에 남기지 않는다
    assert not any("없는약정" in key for _, key in rows.rows)


def test_store_failure_is_reported_and_retried_on_request():
    inner = Counting(fail=True)
    safety = StoredDrugSafety(inner, InMemoryDrugSafetyLookups())
    meds = [med(1, "수면정 (예시)", "20261215", 3)]
    check(meds, safety=safety)
    settle(safety)
    assert len(inner.asked) == MAX_TRIES
    body = check(meds, safety=safety)
    assert ([u.reason for u in body.unchecked], body.pending) == ([service.LOOKUP_FAILED], [])
    inner.fail = False
    safety.forget_failures()
    assert check(meds, safety=safety).pending == ["수면정 (예시)"]
    settle(safety)
    assert [c.type for c in check(meds, safety=safety).cautions] == ["narcotic"]


def test_store_old_row_is_used_and_refreshed():
    inner, rows = Counting(), InMemoryDrugSafetyLookups()
    safety = StoredDrugSafety(inner, rows)
    meds = [med(1, "수면정 (예시)", "20261215", 3)]
    check(meds, safety=safety)
    settle(safety)
    key = next(k for k in rows.rows if k[0] == FACT)
    rows.rows[key] = (rows.rows[key][0], datetime.now(UTC) - FRESH - timedelta(days=1))
    assert check(meds, safety=safety).pending == []
    settle(safety)
    assert len(inner.asked) == 2 and datetime.now(UTC) - rows.rows[key][1] < FRESH


def test_limits_pending_is_not_safe():
    rows = InMemoryDrugSafetyLookups()
    safety = StoredDrugSafety(MockDrugSafety(), rows)
    meds = [med(1, "수면정 (예시)", "20261215", 3)]
    check(meds, safety=safety)
    settle(safety)
    del rows.rows[(LIMITS, "")]
    body = check(meds, safety=safety)
    assert (body.pending, body.no_limit) == (["수면정 (예시)"], [])


def test_register_prefetches_only_that_medicine(client, auth_headers):
    repo, inner = InMemoryMedicationsRepository(), Counting()
    safety = StoredDrugSafety(inner, InMemoryDrugSafetyLookups())
    app.dependency_overrides[medications_repo_dep] = lambda: repo
    app.dependency_overrides[caution_prefetch_dep] = lambda: safety
    body = {"product_name": "수면정 (예시)", "dispense_date": date.today().strftime("%Y%m%d"), "days_total": "3", "time_slots": ["아침"]}
    res = client.post("/api/v1/medications", json=body, headers=auth_headers)
    assert res.status_code == 201, res.text
    settle(safety)
    assert [a[2] for a in inner.asked] == ["수면정 (예시)"]


def test_prefetch_problem_does_not_break_registration():
    class Broken(MockDrugSafety):
        def limits(self):
            raise RuntimeError("DB 꺼짐")

    service.prefetch(None, None, Broken(), "1")
    service.prefetch(None, None, None, "1")
