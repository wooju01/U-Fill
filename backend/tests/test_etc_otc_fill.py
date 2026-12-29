"""전문/일반 구분 채우기: 허가정보 → 없으면 DUR, 둘 다 없으면 None (짐작하지 않음). 2026-12-29."""

import httpx

from app import dependencies
from app.providers.drug_label.mfds import MfdsDrugLabel


class _Dur:
    def __init__(self, value: str = "", fail: bool = False) -> None:
        self.value, self.fail, self.asked = value, fail, []

    def fetch_etc_otc(self, item_seq: str) -> str:
        self.asked.append(item_seq)
        if self.fail:
            raise RuntimeError("DUR 실패")
        return self.value


def _label(permit_items: list[dict], dur: _Dur | None = None) -> MfdsDrugLabel:
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json={"body": {"items": permit_items}})

    return MfdsDrugLabel("http://e", "http://permit", "key", 5, transport=httpx.MockTransport(handler), dur=dur)


def test_permit_value_first():
    dur = _Dur("전문의약품")
    label = _label([{"ITEM_SEQ": "1", "ETC_OTC_CODE": "일반의약품"}], dur)
    assert label.etc_otc_of("1") == "일반의약품"
    assert dur.asked == []  # 허가정보에서 찾으면 DUR은 부르지 않음


def test_dur_when_permit_missing():
    dur = _Dur("일반의약품")
    assert _label([], dur).etc_otc_of("1") == "일반의약품"
    assert dur.asked == ["1"]


def test_other_item_in_permit_answer_is_ignored():
    assert _label([{"ITEM_SEQ": "2", "ETC_OTC_CODE": "전문의약품"}], _Dur("")).etc_otc_of("1") is None


def test_none_when_both_missing_or_dur_fails():
    assert _label([], _Dur("")).etc_otc_of("1") is None
    assert _label([], _Dur(fail=True)).etc_otc_of("1") is None
    assert _label([], None).etc_otc_of("1") is None


def test_no_key_or_code_returns_none():
    assert MfdsDrugLabel("http://e", "http://permit", "", 5).etc_otc_of("1") is None
    assert _label([]).etc_otc_of("") is None


def test_empty_codes_only_from_human_without_value():
    from types import SimpleNamespace as NS

    human, animal = NS(kind="human"), NS(kind="animal")
    new = [
        (NS(item_code="1", etc_otc=None), human),
        (NS(item_code="2", etc_otc="전문의약품"), human),
        (NS(item_code="3", etc_otc=None), animal),
        (NS(item_code="", etc_otc=None), human),
    ]
    assert dependencies._empty_etc_otc(new) == ["1"]


def test_fill_skips_when_drug_db_is_mock(monkeypatch):
    # 테스트는 conftest가 모두 mock — DB도 식약처도 부르지 않고 끝나야 한다
    called = []
    monkeypatch.setattr(dependencies.factory, "make_drug_label", lambda s: called.append(s))
    dependencies.fill_etc_otc_in_background(["1"], dependencies.get_settings())
    assert called == []
