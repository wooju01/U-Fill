"""식약처 자료로 복용 주의 판정 자료를 만든다.

- 의약품 제품 허가정보(상세): 주성분과 양(MATERIAL_NAME), 성분 코드(MAIN_ITEM_INGR), 마약류 구분(NARCOTIC_KIND_CODE).
  심평원 보험코드(EDI_CODE)로 바로 찾을 수 있어 이름이 조금 달라도 정확하다.
- DUR 성분정보(DURIrdntInfoService03): 용량주의(하루 최대 용량)·투여기간주의(최대 투여일수).
  품목정보의 같은 조회에는 기준 값이 비어 있어(실측) 성분정보를 쓴다. 이 서비스는 …List02 조회만 있다.
거의 바뀌지 않는 자료라 서버 메모리에 하루 기억한다 (실패는 기억하지 않음).
"""

import re
import threading
import time
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from typing import Any

import httpx

from app.core.exceptions import AppError
from app.providers.drug_safety.base import DrugFact, DrugSafetyProvider
from app.providers.public_data.dur import DurApiClient, group_combo_taboos
from app.rules.intake_limits import Limit, Strength, parse_max_qty, parse_pers, to_mg

TTL_SECONDS = 86400
_RETRIES = 2
_ROWS = 100
_DOSE_OP = "getCpctyAtentInfoList02"
_PERIOD_OP = "getMdctnPdAtentInfoList02"
_AS_FORM = re.compile(r"^(.+?)\s*(?:\(으\)|으)?로서\s*(\d[\d,.]*)\s*(마이크로그램|밀리그램|그램|mg|㎎|g|㎍|μg)")


def _text(value: Any) -> str:
    return "" if value is None else str(value).strip()


def _squash(text: str) -> str:
    return re.sub(r"\s+", "", text)


def parse_strengths(material: str, main_ingredients: str) -> tuple[Strength, ...]:
    """허가정보의 MATERIAL_NAME → 주성분 양.

    '총량 : 1정(235mg) 중|성분명 : 슈도에페드린염산염|분량 : 60|단위 : 밀리그램|규격 : BP|성분정보 :;총량 : …'
    두 번째 층의 총량이 비어 있으면(타이레놀8시간이알) 앞 줄의 총량을 이어받는다.
    """
    codes = {_squash(name): code for code, name in re.findall(r"\[([A-Z]\d+)\]([^|\[]*)", main_ingredients or "")}
    out: list[Strength] = []
    pers: tuple[tuple[float, str], ...] = ()
    for block in (material or "").split(";"):
        cells = {}
        for cell in block.split("|"):
            key, _, value = cell.partition(":")
            cells[key.strip()] = value.strip()
        name = cells.get("성분명", "")
        if not name:
            continue
        pers = parse_pers(cells.get("총량", "")) or pers
        as_form = _AS_FORM.match(cells.get("성분정보", ""))
        out.append(
            Strength(
                name=name,
                amount_mg=to_mg(cells.get("분량", ""), cells.get("단위", "")),
                pers=pers,
                code=codes.get(_squash(name), ""),
                as_name=as_form[1].strip() if as_form else "",
                as_mg=to_mg(as_form[2].rstrip(".,"), as_form[3]) if as_form else None,
            )
        )
    return tuple(out)


def _bare(name: str) -> str:
    return _squash(re.sub(r"\([^)]*\)", "", name)).rstrip("_")


def _name_key(name: str) -> str:
    """이름 비교용: 괄호·띄어쓰기를 빼고 캡슐·함량 단위 표기를 맞춘다."""
    return re.sub(r"(\d)(?:㎎|[mM][gG]|밀리그[램람])", r"\1mg", re.sub(r"캅셀|캡셀", "캡슐", _bare(name)))


def to_fact(item: dict, strength_unknown: bool = False) -> DrugFact:
    return DrugFact(
        item_code=_text(item.get("ITEM_SEQ")),
        product_name=_text(item.get("ITEM_NAME")),
        strengths=parse_strengths(_text(item.get("MATERIAL_NAME")), _text(item.get("MAIN_ITEM_INGR"))),
        narcotic=_text(item.get("NARCOTIC_KIND_CODE")),
        strength_unknown=strength_unknown,
    )


def pick_by_name(items: list[dict], name: str) -> DrugFact | None:
    """이름이 같은 약. 없으면 뒤에 함량만 더 붙은 약('슬리펠정' → '슬리펠정25밀리그램').

    함량이 여러 가지면 성분 구성·마약류가 모두 같을 때만, 함량은 모르는 것으로 돌려준다. 비슷한 이름은 쓰지 않는다.
    """
    key = _name_key(name)
    active_first = sorted(items, key=lambda i: _text(i.get("CANCEL_NAME")) != "정상")
    named = [(_name_key(_text(i.get("ITEM_NAME"))), i) for i in active_first]
    if same := [i for n, i in named if n == key]:
        return to_fact(same[0])
    longer = [i for n, i in named if n.startswith(key) and re.match(r"\d", n[len(key) :])]
    facts = [to_fact(i, strength_unknown=len(longer) > 1) for i in longer]
    kinds = {(f.narcotic, tuple(sorted({s.name for s in f.strengths}))) for f in facts}
    return facts[0] if len(kinds) == 1 else None


def parse_limits(dose_rows: list[dict], period_rows: list[dict]) -> list[Limit]:
    """DUR 성분정보 줄 → 기준. 삭제된 기준과 하루 mg·일수로 읽을 수 없는 기준은 뺀다."""
    limits = []
    for row, is_dose in [*((r, True) for r in dose_rows), *((r, False) for r in period_rows)]:
        if _text(row.get("DEL_YN")) not in ("", "정상"):
            continue
        name, remark = _text(row.get("INGR_NAME")), _text(row.get("REMARK"))
        size = 1
        if _text(row.get("MIX_TYPE")) == "복합":
            size += len(re.findall(r"\[D\d+\]", _text(row.get("MIX_INGR"))))
            if size == 1:  # 무엇과 섞인 약의 기준인지 모름
                continue
        base = {
            "ingredient": name,
            "codes": frozenset(re.findall(r"\[(M\d+)\]", _text(row.get("ORI_INGR")))),
            "size": size,
            "form": _text(row.get("FORM_NAME")) or ("주사제" if "주사" in remark else ""),
        }
        if is_dose:
            if parsed := parse_max_qty(_text(row.get("MAX_QTY")), name):
                limits.append(Limit(**base, parts=parsed[0], condition=parsed[1]))
        elif m := re.fullmatch(r"(\d+)\s*일", _text(row.get("MAX_DOSAGE_TERM"))):
            limits.append(Limit(**base, days=int(m[1])))
    return limits


class MfdsDrugSafety:
    def __init__(
        self,
        permit_url: str,
        permit_key: str,
        ingredient_url: str,
        dur_key: str,
        dur: DurApiClient,
        timeout: float,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self._permit_url, self._permit_key = permit_url, permit_key
        self._ingredient_url, self._dur_key = ingredient_url.rstrip("/"), dur_key
        self._dur, self._timeout, self._transport = dur, timeout, transport

    def _get(self, url: str, params: dict) -> dict:
        """응답 body. 키가 주소에 들어가므로 원래 예외를 잇지 않고 오류 종류만 남긴다."""
        reason = ""
        for attempt in range(_RETRIES):
            try:
                with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
                    res = client.get(url, params={"type": "json", "pageNo": 1, **params})
                res.raise_for_status()
                data = res.json()
                if _text((data.get("header") or {}).get("resultCode")) in ("", "00"):
                    return data.get("body") or {}
                reason = "오류 응답"
            except httpx.HTTPStatusError as e:
                reason = f"HTTP {e.response.status_code}"
                if e.response.status_code < 500:
                    break
            except (httpx.HTTPError, ValueError, AttributeError) as e:
                reason = type(e).__name__
            if attempt + 1 < _RETRIES:
                time.sleep(1)
        raise AppError("PUBLIC_API_ERROR", f"식약처 조회 실패({url.rsplit('/', 1)[-1]}): {reason}", 502)

    @staticmethod
    def _items(body: dict) -> list[dict]:
        """항목이 {"item": {...}}로 한 번 더 감싸여 오기도 한다 (DUR 성분정보)."""
        return [i["item"] if isinstance(i.get("item"), dict) else i for i in body.get("items") or []]

    def _permits(self, **params: Any) -> list[dict]:
        return self._items(self._get(self._permit_url, {"serviceKey": self._permit_key, "numOfRows": 30, **params}))

    def find(self, insurance_code: str, item_code: str, name: str) -> DrugFact | None:
        if re.fullmatch(r"\d{9}", insurance_code):
            for item in self._permits(edi_code=insurance_code):
                if insurance_code in _text(item.get("EDI_CODE")).split(","):
                    return to_fact(item)
        if item_code:
            for item in self._permits(item_seq=item_code):
                if _text(item.get("ITEM_SEQ")) == item_code:
                    return to_fact(item)
        bare = _bare(name)
        # 'mg'와 '밀리그램'은 제품마다 다르게 적혀 있어, 못 찾으면 숫자 앞까지만으로 한 번 더 찾는다
        for word in dict.fromkeys([bare, re.split(r"\d", bare)[0]]):
            if len(word) >= 2 and (fact := pick_by_name(self._permits(item_name=word), name)):
                return fact
        return None

    def _rows(self, op: str) -> list[dict]:
        def page(number: int) -> dict:
            url = f"{self._ingredient_url}/{op}"
            return self._get(url, {"serviceKey": self._dur_key, "pageNo": number, "numOfRows": _ROWS})

        first = page(1)
        rows = self._items(first)
        pages = -(-int(first.get("totalCount") or 0) // _ROWS)
        if pages > 1:
            with ThreadPoolExecutor(max_workers=4) as pool:
                for body in pool.map(page, range(2, pages + 1)):
                    rows += self._items(body)
        return rows

    def limits(self) -> list[Limit]:
        return parse_limits(self._rows(_DOSE_OP), self._rows(_PERIOD_OP))

    def combo_taboos(self, item_code: str) -> list[dict]:
        return group_combo_taboos(self._dur.fetch_combo_taboos(item_code)[0])

    def efficacy_groups(self, item_code: str) -> list[str]:
        return self._dur.fetch_efficacy_groups(item_code)


class CachedDrugSafety:
    """조회 결과를 서버 메모리에 하루 기억한다. 없는 약(None)도 기억하고, 실패(예외)는 기억하지 않는다."""

    def __init__(self, inner: DrugSafetyProvider) -> None:
        self._inner = inner
        self._saved: dict[tuple, tuple[float, Any]] = {}
        self._limits_lock = threading.Lock()

    def _remember(self, key: tuple, fetch: Callable[[], Any]) -> Any:
        saved = self._saved.get(key)
        if saved and time.monotonic() - saved[0] < TTL_SECONDS:
            return saved[1]
        value = fetch()
        self._saved[key] = (time.monotonic(), value)
        return value

    def find(self, insurance_code: str, item_code: str, name: str) -> DrugFact | None:
        key = ("find", insurance_code, item_code, name)
        return self._remember(key, lambda: self._inner.find(insurance_code, item_code, name))

    def limits(self) -> list[Limit]:
        with self._limits_lock:  # 동시에 온 요청이 같은 목록을 두 번 받지 않게
            return self._remember(("limits",), self._inner.limits)

    def combo_taboos(self, item_code: str) -> list[dict]:
        return self._remember(("taboos", item_code), lambda: self._inner.combo_taboos(item_code))

    def efficacy_groups(self, item_code: str) -> list[str]:
        return self._remember(("efficacy", item_code), lambda: self._inner.efficacy_groups(item_code))
