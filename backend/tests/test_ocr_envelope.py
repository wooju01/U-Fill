import base64
import io
import json

import httpx
import pytest
from PIL import Image

from app.core.exceptions import AppError
from app.repositories.drugs import closest_by_letters
from app.providers.ocr import surya
from app.providers.ocr.surya import MIN_WIDTH, SuryaOCR, html_to_lines, prepare_image
from app.schemas.ocr import EnvelopeDrug
from app.providers.ocr.base import OcrReading
from app.services.ocr import (
    _extract,
    analyze_envelope,
    check_edited_name,
    check_names,
    extract_envelope_drugs,
    hide_unclear_names,
    line_scores,
    name_confidence,
    search_term,
    unclear_marks,
    unit_for,
    public_lines,
)
from tests.conftest import assert_error, assert_ok


@pytest.fixture(autouse=True)
def _agree_before_photo_api(request):
    """API를 부르는 테스트는 건강정보 동의를 먼저 한다 (사진 분석은 동의가 있어야 한다, 2026-12-29)."""
    if "auth_headers" in request.fixturenames:
        request.getfixturevalue("health_consent")


def _png(width: int, height: int) -> bytes:
    buf = io.BytesIO()
    Image.new("RGB", (width, height), "white").save(buf, format="PNG")
    return buf.getvalue()


def test_envelope_extracts_names_and_dosage(client, auth_headers):
    files = {"image": ("envelope.jpg", b"fake-image", "image/jpeg")}
    body = assert_ok(client.post("/api/v1/ocr/envelope", files=files, headers=auth_headers))
    assert body["extracted_names"] == ["해열진통정500mg (예시)"]
    assert body["drugs"] == [
        # 약 데이터의 '해열진통정 500mg (예시)'와 띄어쓰기만 달라서 확인됨
        {"name": "해열진통정500mg (예시)", "amount": "1", "unit": "정", "times_per_day": 3, "days": 3, "timing": None,
         "verified": True, "unclear": False, "read_text": None, "truncated": False, "not_found": False, "cancelled": None, "cancelled_date": None, "lookup_failed": False, "unclear_fields": [], "suggestions": [], "suggestion_units": {}},
        # OCR이 '1알술박'으로 잘못 읽은 단위는 이름의 제형(캡슐)으로 채운다.
        # 또렷하게 읽었지만 약 데이터에 없고 비슷한 이름도 없음 → '약 데이터에서 찾지 못했어요'
        {"name": "소화캡슐 (예시)", "amount": "1", "unit": "캡슐", "times_per_day": 2, "days": 3, "timing": None,
         "verified": False, "unclear": False, "read_text": None, "truncated": False, "not_found": True, "cancelled": None, "cancelled_date": None, "lookup_failed": False, "unclear_fields": [], "suggestions": [], "suggestion_units": {}},
    ]
    # 읽은 글자는 표 제목 줄부터, 개인정보 줄은 빠진다
    assert body["lines"][0].startswith("약품사진")
    assert not any("환자" in line for line in body["lines"])


def test_envelope_rejects_non_image(client, auth_headers):
    files = {"image": ("a.txt", b"hello", "text/plain")}
    assert_error(client.post("/api/v1/ocr/envelope", files=files, headers=auth_headers), 400, "INVALID_FILE")


# 실제 Surya가 읽은 봉투 글자 (실측, 글자를 틀리게 읽은 부분 그대로)
SURYA_LINES = [
    "4,800 원",
    "· 원자정보:",
    "약품사진 | 약품명 | 목약안내(부약일/보수/일수) | 주의사항",
    "레보프라이트정",
    "백색의 원형 정제 | 【위장문동조율 및 진경제】",
    "위한관 용성 조절제 | 1정복3회7일분",
    "기밀용기, 상온보관,",
    "액체용질",
    "역사던캡슐150mg",
    "종진한 상부 환색, 하부 | 【H2 차단제】",
    "위산화의 회체제, 위적항, 상이지침결정,",
    "위신도 역동결정 하한 자피제 | 1알술박2회7일분",
    "에디약디에스장용갑낼 [정장제]",
    "상·백색·허·백색의... | 분말 운상균제제로장내세균충을 청상화·",
    "장내세균충이 이상에 의한 정장, 번비, 취한 | 1림승제3회3일분",
    "세크런캡슐",
    "각종 감염증 치료 | 1캡슐씩 3회 3일분",
    # 끝 글자를 틀리게 읽었지만 뒤에 [약 종류]가 붙어 있으면 이름으로 본다 (단위는 모르면 비움)
    "에디약디에스장용잡별 [정장제]",
    "장내세균충이 이상에 의한 정장 | 1흡승제3회3일분",
    "1일 3회 3일분 ○식후 즉시",
]


def test_extract_pairs_name_with_following_dosage():
    drugs = [(d.name, d.amount, d.unit, d.times_per_day, d.days) for d in extract_envelope_drugs(SURYA_LINES)]
    assert drugs == [
        ("레보프라이트정", "1", "정", 3, 7),
        ("역사던캡슐150mg", "1", "캡슐", 2, 7),
        ("에디약디에스장용갑낼", "1", "캡슐", 3, 3),
        ("세크런캡슐", "1", "캡슐", 3, 3),
        ("에디약디에스장용잡별", "1", None, 3, 3),
    ]


def test_extract_keeps_unknown_values_empty():
    # 이름 없이 복용방법만, 복용방법 없이 이름만 읽혔으면 빈 값으로 둔다 (지어내지 않음)
    drugs = extract_envelope_drugs(["약품명", "0.5정씩2회5일분", "타이레놀정(예시)"])
    assert (drugs[0].name, drugs[0].amount, drugs[0].unit) == (None, "0.5", "정")
    assert (drugs[1].name, drugs[1].amount, drugs[1].times_per_day) == ("타이레놀정(예시)", None, None)


# 실제 Surya가 읽은 다른 모양의 봉투: 표의 칸이 나뉘고, 아래에 문장으로 복용방법이 또 있음
SPLIT_LINES = [
    "정정호(예시) 님 (만 72세 / 여)",
    "약품 | 약품명 | 효능 | 1회 | 횟수 | 일수",
    "트리메부틴정100mg",
    "트리메부틴말레산염 100mg | 위장운동 조절 | 1정 | 3회 | 5일",
    "무코스타정100mg",
    "레바미피드 100mg | 위점막 보호 | 1정 | 3회 | 5일",
    "복용 방법",
    "· 트리메부틴정100mg : 1회 1정, 1일 3회 식후 30분",
    "· 무코스타정100mg : 1회 1정, 1일 3회 식후 30분",
]


def test_extract_split_cells_and_sentence_merge():
    drugs = [(d.name, d.amount, d.unit, d.times_per_day, d.days, d.timing) for d in extract_envelope_drugs(SPLIT_LINES)]
    # '1정' 칸은 이름이 아니고, 같은 약이 문장에 또 나와도 하나로 합친다. 일수는 표, 복용 시간은 문장에서
    assert drugs == [
        ("트리메부틴정100mg", "1", "정", 3, 5, "식후 30분"),
        ("무코스타정100mg", "1", "정", 3, 5, "식후 30분"),
    ]


def test_table_wins_over_sentence():
    # 표에서 읽은 값을 먼저 쓰고, 문장은 빈 값만 채운다
    lines = ["약품명", "가나정(예시)", "효능 | 2정 | 3회 | 5일", "· 가나정(예시) : 1회 1정, 1일 2회 식전 30분"]
    d = extract_envelope_drugs(lines)[0]
    assert (d.amount, d.times_per_day, d.days, d.timing) == ("2", 3, 5, "식전 30분")


def test_sentence_only_has_no_days():
    d = extract_envelope_drugs(["약품명", "· 가나캡슐(예시) : 1회 1캡슐, 1일 2회 취침 전"])[0]
    assert (d.name, d.amount, d.unit, d.times_per_day, d.days, d.timing) == ("가나캡슐(예시)", "1", "캡슐", 2, None, "취침 전")


# 실제 Surya가 읽은 약제비 영수증 (이름은 예시로 바꿈): 숫자만 있는 복용방법 표 + 오른쪽 복약안내 칸
RECEIPT_LINES = [
    "환자성명 | 홍길동(예시)",
    "약제비충액 | 22,310",
    "비급여[전백분인] ③ | 0",
    "총수납금액 | 현금영수증 0",
    "사업자등록번호 | 000-00-00000",
    "투약량 | 횟수 | 일수",
    "씨레메드캡슬 100mg | 1 | 2 | 7",
    "라베 졸정 10mg | 1 | 2 | 7",
    "액손SR정 | 1 | 2 | 7",
    "복약안내 1일 3회 일분 매",
    "짜레메드캡슬 100mg (소염진통제)",
    "An illustration showing a white capsule with a blue cap on the left",
    "액손SR정 (근아완제)",
]


def test_receipt_number_table_and_table_drugs_only():
    drugs = [(d.name, d.amount, d.unit, d.times_per_day, d.days) for d in extract_envelope_drugs(RECEIPT_LINES)]
    # 금액 줄은 약이 아니고, 표 밖에 이름만 따로 적힌 약('짜레메드캡슬')은 빠진다
    assert drugs == [
        ("씨레메드캡슬 100mg", "1", "캡슐", 2, 7),
        ("라베 졸정 10mg", "1", "정", 2, 7),
        ("액손SR정", "1", "정", 2, 7),
    ]


# 실제 Surya가 읽은 다른 약제비 영수증 봉투 (개인정보 줄은 뺌): 표 제목이 여러 줄로 나뉨, 숫자만 있는 복용방법,
# 오른쪽 영수증 칸을 틀리게 읽은 글자('야간'→'여간', '약제비총액'→'약제내용액')
SPLIT_HEADER_RECEIPT_LINES = [
    "이름과 약을 꼭 확인하세요. + 내복약 +",
    "약품명 및 용량 | 복 용 법 | 1 회",
    "투약량 | 1 일",
    "투여량수 | 투 약",
    "일 수",
    "삼진디아제판정2일리그람 (항불안제)",
    "- 진정 및 안정 효과를 나타내으로써 각종 불안장애를 개선하는 약 | | 1.00 | 3 | 1",
    "라니스정 (위산과다증약)",
    "- 위산 분비를 억제함으로써 각종 위산과다증상을 개선하는 약 | | 1.00 | 3 | 1",
    "동광복시스로마이신정 (항생제)",
    "- 새균의 단백질 항성을 억제하여 항균작용을 나타내는 약 | | 1.00 | 3 | 1",
    "세브론랩솔 (거담제)",
    "- 점액용해 작용을 통해 재담배를 근관증상을 완화시키는 약 | | 1.00 | 3 | 1",
    "○ ○ 약 국",
    "(제기 11호사식) 약제비 계산서·영수증",
    "투 약 일 수 | 1",
    "이간(공휴일)조제 | 여간 [ V ] (공휴일) [ ]",
    "약제내용액(①+②+③) | 6,880 원",
    "현 금 | 2,000 원",
    "현금증액수 | 신생환전액",
]


def test_split_header_number_table_reads_all_drugs():
    drugs = [(d.name, d.amount, d.unit, d.times_per_day, d.days) for d in extract_envelope_drugs(SPLIT_HEADER_RECEIPT_LINES)]
    # 여러 줄 제목도 표로 알아보고 '1.00 | 3 | 1'을 1회 1·하루 3회·1일로 읽는다.
    # 끝 글자를 틀리게 읽은 이름('…2일리그람', '세브론랩솔')도 숫자 칸 앞에 있으면 이름으로 받는다. 영수증 글자는 약이 아니다
    assert drugs == [
        ("삼진디아제판정2일리그람 (항불안제)", "1", "정", 3, 1),
        ("라니스정 (위산과다증약)", "1", "정", 3, 1),
        ("동광복시스로마이신정 (항생제)", "1", "정", 3, 1),
        ("세브론랩솔 (거담제)", "1", None, 3, 1),
    ]


def test_receipt_cells_are_not_names_without_table():
    # 복용방법 표를 못 알아본 봉투에서도 영수증 칸의 글자는 약 이름으로 넣지 않는다
    lines = ["약품명", "가나정(예시)", *SPLIT_HEADER_RECEIPT_LINES[14:]]
    assert [d.name for d in extract_envelope_drugs(lines)] == ["가나정(예시)"]


def test_split_header_public_lines_start_at_title():
    assert public_lines(SPLIT_HEADER_RECEIPT_LINES)[0] == "약품명 및 용량 | 복 용 법 | 1 회"


class _Catalog:
    """비슷한 이름 찾기 가짜 약 데이터."""

    def __init__(self, names: dict[str, list[str]], products: list[str] | None = None):
        self.names = names
        self.products = products or []  # 제품명 전체 (글자 포함 찾기용)
        self.queries: list[str] = []

    def similar_names(self, kind, name, limit):
        self.queries.append(name)
        return self.names.get(name, [])[:limit]

    def names_containing(self, kind, part, limit):
        return [p for p in self.products if part in p][:limit]

    def names_starting(self, kind, prefix, limit):
        return sorted((p for p in self.products if p.startswith(prefix)), key=len)[:limit]

    def names_by_letters(self, kind, name, limit):
        return closest_by_letters(name, self.products, limit)


def test_check_names_verified_or_suggestions_without_renaming():
    catalog = _Catalog({
        "라니스정": ["라니스정", "라니스정150mg"],
        "동광복시스로마이신정": ["동광록시스로마이신정", "록시스로마이신정", "가나정", "다라정"],
    })
    drugs = [EnvelopeDrug(name="라니스정 (위산과다증약)"), EnvelopeDrug(name="동광복시스로마이신정 (항생제)"),
             EnvelopeDrug(name="세브론랩솔"), EnvelopeDrug(name=None, amount="1")]
    checked = check_names(drugs, catalog)
    # 괄호 속 약 종류는 빼고 찾는다
    assert catalog.queries == ["라니스정", "동광복시스로마이신정", "세브론랩솔"]
    assert (checked[0].verified, checked[0].suggestions) == (True, [])
    # 읽은 이름은 그대로 두고 비슷한 이름은 최대 3개
    assert checked[1].name == "동광복시스로마이신정 (항생제)"
    assert (checked[1].verified, checked[1].suggestions) == (False, ["동광록시스로마이신정", "록시스로마이신정", "가나정"])
    assert (checked[2].verified, checked[2].suggestions) == (False, [])
    assert checked[3].suggestions == []


def test_special_chars_around_name_are_trimmed():
    # 이름 앞뒤의 특수 문자는 떼고 이름으로 본다 (짝이 맞는 괄호는 남김)
    cells = ["*가나정500mg", "가나정*", "※가나정", "▶가나정◀", '"가나정"', "#가나정;", "가나정(예시))", "가나캡슐 [정장제]*"]
    names = [extract_envelope_drugs(["약품명 | 복용법", f"{c} | 1정씩3회7일분"])[0].name for c in cells]
    assert names == ["가나정500mg", "가나정", "가나정", "가나정", "가나정", "가나정", "가나정(예시)", "가나캡슐"]


def test_capsule_misread_is_verified_as_capsule():
    # '캡술·캡슬·캡 술'은 약 데이터와 견줄 때 '캡슐'로 보고, 확인되면 이름도 '캡슐'로 고친다
    catalog = _Catalog({"가나캡슐": ["가나캡슐"]})
    drugs = [EnvelopeDrug(name="가나캡술"), EnvelopeDrug(name="가나캡슬 (예시)"), EnvelopeDrug(name="가나캡 술"),
             EnvelopeDrug(name="다라캡술")]
    checked = check_names(drugs, catalog)
    assert [(d.name, d.verified) for d in checked] == [
        ("가나캡슐", True), ("가나캡슐 (예시)", True), ("가나캡슐", True), ("다라캡술", False),
    ]


def test_match_name_treats_spellings_as_same():
    from app.repositories.drugs import match_name

    # '캡셀·캅셀/캡슐', 함량의 '그람/그램'은 같은 글자로 본다. 숫자 뒤 단위가 아닌 '그람'은 그대로
    assert match_name("가나캡셀200밀리그람 (예시)") == match_name("가나캡슐200밀리그램") == "가나캡슐200mg"
    assert match_name("가나캅셀") == "가나캡슐"
    assert match_name("그람정") == "그람정"
    # 'mg·㎎'과 '밀리그램'도 같은 글자. 함량 숫자가 다르거나 mcg면 다른 이름
    same = "라마정25mg"
    assert all(match_name(n) == same for n in ("라마정25밀리그램", "라마정25 MG", "라마정25㎎", "라마정25밀리그람"))
    assert match_name("라마정50mg") != same and match_name("라마정25mcg") != same
    product = "라마정25밀리그램(예시성분)"
    catalog = _Catalog({same: [product], "라마정50mg": [product]})
    checked = check_names([EnvelopeDrug(name="라마정25mg"), EnvelopeDrug(name="라마정50mg")], catalog)
    assert [(d.name, d.verified) for d in checked] == [("라마정25밀리그램", True), ("라마정50mg", False)]
    assert checked[1].suggestions == [product]


def test_spelling_difference_is_verified_with_official_name():
    # 글자 표기만 다르면 확인됨 + 약 데이터의 이름 (사용자 결정)
    catalog = _Catalog({"가나캡슐200mg": ["가나캡슐200밀리그램(예시성분)"], "다라캡슐": ["다라캅셀"]})
    checked = check_names([EnvelopeDrug(name="가나캡셀200밀리그람"), EnvelopeDrug(name="다라캅셀")], catalog)
    assert [(d.name, d.verified) for d in checked] == [("가나캡슐200밀리그램", True), ("다라캅셀", True)]


def test_wrong_suggestions_do_not_stop_variant_search():
    # 함량만 닮은 엉뚱한 제안이 있어도 앞·뒤 한 글자를 뺀 검색어로 더 찾는다 (실측 모양, 이름은 예시)
    lines = ["약품명 | 복용법", "유가나캡셀200밀리그람 | 1캡슐씩3회3일분"]
    tokens = (("<td>", 1.0), ("유가나캡셀200밀리그람", 0.99), ("</td><td>1캡슐씩3회3일분</td>", 1.0))
    catalog = _Catalog({"유가나캡슐200mg": ["다라캅셀200밀리그람"]})
    asked: list[list[str]] = []

    def lookup(terms):
        asked.append(terms)
        if "가나캡슐" in terms:
            catalog.products.append("뮤가나캡슐200밀리그램")

    res = analyze_envelope(_ReadingOCR(OcrReading(lines=lines, tokens=tokens)), _Jobs(), catalog, b"", lookup)
    # 검색어의 '캡셀'은 '캡슐'로 바꿔 찾는다
    assert asked == [["유가나캡슐"], ["가나캡슐", "유가나캡"]]
    assert res.drugs[0].suggestions == ["뮤가나캡슐200밀리그램", "다라캅셀200밀리그람"]


def test_receipt_public_lines_start_at_table():
    lines = public_lines(RECEIPT_LINES)
    assert lines[0] == "투약량 | 횟수 | 일수"
    assert not any("사업자" in line or "illustration" in line for line in lines)


def test_public_lines_drop_private_info():
    lines = [
        "교부번호 : 1234", "약품명 | 주의사항", "환자정보 : 홍길동(만41세/여)", "el. 031-622-7528", "레보정",
        "부산광역시 테스트구 가상길 23 (가상주소)", "일명로 119", "서울시 예시구 예시동 12",
        "예시약국 약사 홍길동", "· 다른 약을 함께 드실 때는 약사와 상담하세요.",
    ]
    assert public_lines(lines) == ["약품명 | 주의사항", "레보정", "· 다른 약을 함께 드실 때는 약사와 상담하세요."]


def test_html_to_lines_strips_tokens_and_image_alt():
    text = (
        "<|Text|><|0|><|100|><p>조제약 복약안내</p><|Table|><table><tr><th>약품사진<th>약품명"
        '<tr><td><img alt="약품사진 1: 지어낸 설명"/><td>레보정<br/>백색의 원형 정제<td>1정씩3회7일분</table><|im_end!>'
    )
    assert html_to_lines(text) == ["조제약 복약안내", "약품사진 | 약품명", "레보정", "백색의 원형 정제 | 1정씩3회7일분"]


def test_prepare_image_upscales_small_photo():
    img = Image.open(io.BytesIO(prepare_image(_png(479, 300))))
    assert img.width >= MIN_WIDTH - 28 and img.width % 28 == 0 and img.height % 28 == 0


def test_prepare_image_rejects_broken_file():
    with pytest.raises(AppError) as err:
        prepare_image(b"not-an-image")
    assert err.value.code == "INVALID_IMAGE"


def test_surya_sends_prompt_and_reads_html():
    seen = {}

    def handler(request: httpx.Request) -> httpx.Response:
        seen.update(json.loads(request.content))
        return httpx.Response(200, json={"choices": [{"message": {"content": "<p>레보정</p><|im_end!>"}}]})

    ocr = SuryaOCR("http://ocr/v1", "datalab-to/surya-ocr-2.5", 5, transport=httpx.MockTransport(handler))
    assert ocr.extract_lines(_png(100, 100)) == ["레보정"]
    assert seen["model"] == "datalab-to/surya-ocr-2.5"
    assert seen["messages"][0]["content"][0]["image_url"]["url"].startswith("data:image/png;base64,")


def test_surya_server_down_is_standard_error():
    def handler(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("down")

    ocr = SuryaOCR("http://ocr/v1", "m", 5, transport=httpx.MockTransport(handler))
    with pytest.raises(AppError) as err:
        ocr.extract_lines(_png(100, 100))
    assert err.value.code == "OCR_UNAVAILABLE" and err.value.status == 503


@pytest.mark.parametrize("error_line", [
    'error: {"code": 500, "message": "failed to process mtmd chunk", "type": "server_error"}',
    'data: {"error": {"code": 500, "message": "failed to process mtmd chunk", "type": "server_error"}}',
])
def test_surya_stream_error_after_200_is_error_not_empty(error_line):
    # 실측: 답을 보내기 시작한 뒤(200) GPU 오류가 나면 오류 줄이 온다. 전에는 건너뛰어 '찾은 약 0개'로 보였음
    def handler(request: httpx.Request) -> httpx.Response:
        body = 'data: {"choices": [{"delta": {"content": ""}}]}\n\n' + error_line + "\n\n"
        return httpx.Response(200, content=body.encode(), headers={"content-type": "text/event-stream"})

    ocr = SuryaOCR("http://ocr/v1", "m", 5, transport=httpx.MockTransport(handler))
    with pytest.raises(AppError) as err:
        ocr.read(_png(100, 100), on_progress=lambda kind, count: None)
    assert err.value.code == "OCR_ERROR"
    assert err.value.details["server_message"] == "failed to process mtmd chunk"


def test_surya_error_status_keeps_only_server_message():
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(500, json={"error": {"code": 500, "message": "model failed to load"}, "content": "읽은 글자"})

    ocr = SuryaOCR("http://ocr/v1", "m", 5, transport=httpx.MockTransport(handler))
    with pytest.raises(AppError) as err:
        ocr.extract_lines(_png(100, 100))
    assert err.value.details == {"status": 500, "server_message": "model failed to load"}


# 실제 Surya 답의 일부와 글자 조각별 확신 점수 (흐린 봉투 사진 실측 값)
BLURRY_TOKENS = (
    ("<td><img alt=\"세토펜이압서방정 사진\"/>", 1.0),
    ("<td><b>", 1.0),
    ("알", 0.99), ("비", 0.99), ("스", 1.0), ("정", 1.0),
    ("</b><td><b>", 1.0),
    ("세", 1.0), ("토", 0.97), ("펜", 0.39), ("이", 1.0), ("압", 0.15), ("서", 1.0), ("방", 1.0), ("정", 1.0),
    ("</b> (해열", 0.2), ("진통제)", 0.2),
)
BLURRY = OcrReading(lines=["알비스정", "세토펜이압서방정"], tokens=BLURRY_TOKENS)


def test_name_confidence_is_lowest_letter_outside_image_alt():
    assert name_confidence(BLURRY, "알비스정") == 0.99
    # 그림 설명(alt) 속 같은 이름은 보지 않고, 괄호 속 약 종류도 보지 않는다
    assert name_confidence(BLURRY, "세토펜이압서방정 (해열진통제)") == 0.15
    # 점수가 없는 OCR(mock)이나 답에서 못 찾은 이름은 검사하지 않는다
    assert name_confidence(OcrReading(lines=["알비스정"]), "알비스정") is None
    assert name_confidence(BLURRY, "가나정") is None


def test_unclear_name_is_hidden_but_verified_name_is_kept():
    drugs = [
        EnvelopeDrug(name="알비스정", amount="1"),
        EnvelopeDrug(name="세토펜이압서방정", amount="1", suggestions=["세토펜이알서방정"]),
    ]
    hidden = hide_unclear_names(drugs, BLURRY)
    assert (hidden[0].name, hidden[0].unclear) == ("알비스정", False)
    # 흐린 글자가 있으면 이름은 지우고 제안·복용방법은 남긴다
    assert (hidden[1].name, hidden[1].unclear, hidden[1].suggestions, hidden[1].amount) == (
        None, True, ["세토펜이알서방정"], "1")
    # 비교할 수 있게 흐린 글자('펜' 0.39, '압' 0.15)만 '?'로 바꾼 읽힌 글자를 같이 준다
    assert hidden[1].read_text == "세토?이?서방정"
    assert hidden[0].read_text is None
    # 약 데이터에 똑같은 이름이 있으면 점수가 낮아도 읽은 것으로 본다
    verified = hide_unclear_names([drugs[1].model_copy(update={"verified": True})], BLURRY)
    assert verified[0].name == "세토펜이압서방정"


class _BlurryOCR:
    def read_larger(self, image, on_start=None):
        return None

    def read(self, image):
        return OcrReading(lines=["약품명", "세토펜이압서방정", "1정씩3회3일분"], tokens=BLURRY_TOKENS)


def test_all_names_unclear_still_lists_drugs(client, auth_headers):
    from app.dependencies import envelope_ocr_dep
    from app.main import app

    app.dependency_overrides[envelope_ocr_dep] = lambda: _BlurryOCR()
    try:
        files = {"image": ("envelope.jpg", b"fake-image", "image/jpeg")}
        res = client.post("/api/v1/ocr/envelope", files=files, headers=auth_headers)
    finally:
        app.dependency_overrides.pop(envelope_ocr_dep, None)
    # 이름을 하나도 못 읽어도 오류 없이 약마다 '읽을 수 없음'으로 보여 준다 (복용방법은 남김)
    body = assert_ok(res)
    assert body["extracted_names"] == []
    assert [(d["name"], d["unclear"], d["times_per_day"]) for d in body["drugs"]] == [(None, True, 3)]


# 숫자 칸 표: 'HTML 답' 조각과 점수. 하루 횟수 '3'만 흐림
TABLE_TOKENS = (
    ("<tr><td>", 1.0), ("가나정", 0.99), ("</td><td>", 1.0), ("1.00", 0.98), ("</td><td>", 1.0),
    ("3", 0.31), ("</td><td>", 1.0), ("7", 0.97), ("</td></tr>", 1.0),
)
TABLE_LINES = ["투약량 | 횟수 | 일수", "가나정 | 1.00 | 3 | 7"]


def test_line_scores_follow_html_answer():
    scores = line_scores(OcrReading(lines=TABLE_LINES, tokens=TABLE_TOKENS), TABLE_LINES[1])
    assert scores[0] == 0.99 and scores[TABLE_LINES[1].index("3")] == 0.31
    assert scores[TABLE_LINES[1].index("|")] is None
    # 답에 없는 줄은 None (검사하지 않음)
    assert line_scores(OcrReading(lines=TABLE_LINES, tokens=TABLE_TOKENS), "다라정 | 1 | 2 | 3") is None


class _Jobs:
    def save(self, job):
        pass


class _ReadingOCR:
    def __init__(self, reading, larger=None):
        self.reading, self.larger, self.reread = reading, larger, 0

    def read_larger(self, image, on_start=None):
        self.reread += 1
        if on_start and self.larger:
            on_start()
        return self.larger

    def read(self, image):
        return self.reading


def test_unclear_dosage_value_only_is_hidden():
    res = analyze_envelope(_ReadingOCR(OcrReading(lines=TABLE_LINES, tokens=TABLE_TOKENS)), _Jobs(), _Catalog({}), b"")
    d = res.drugs[0]
    # 흐린 하루 횟수만 지우고 1회 양·일수는 그대로
    assert (d.name, d.amount, d.unit, d.times_per_day, d.days, d.unclear_fields) == ("가나정", "1", "정", None, 7, ["times_per_day"])


def test_sentence_dosage_positions_are_recorded():
    lines = ["약품명", "· 가나정 : 1회 1정, 1일 3회 식후 30분 5일분"]
    _, src = _extract(lines)[0]
    line = lines[1]
    assert {k: line[a:b] for k, (_, a, b) in src.items()} == {"amount": "1", "read_unit": "정", "times": "3", "days": "5"}


def test_unclear_marks_point_at_blurry_letters_and_repeated_lines_keep_own_scores():
    tokens = (("<p>", 1.0), ("기체", 0.99), ("용기", 0.99), ("</p><p>", 1.0), ("기체", 0.2), ("용기", 0.99), ("</p>", 1.0))
    reading = OcrReading(lines=["기체용기", "기체용기"], tokens=tokens)
    # 같은 글자 줄이 두 번 있어도 줄 순서대로 제자리 점수를 쓴다: 두 번째 줄의 '기체'만 흐림
    assert unclear_marks(reading, [0, 1]) == [[], [0, 1]]
    # 점수를 못 주는 OCR이면 표시 없음
    assert unclear_marks(OcrReading(lines=["기체용기"]), [0]) == [[]]


def test_response_has_marks_for_shown_lines():
    res = analyze_envelope(_ReadingOCR(OcrReading(lines=TABLE_LINES, tokens=TABLE_TOKENS)), _Jobs(), _Catalog({}), b"")
    assert res.lines == TABLE_LINES
    assert res.line_marks == [[], [TABLE_LINES[1].index("3")]]


# 흐린 봉투 실측: '에디약디에스장용잡별'(실제 메디락디에스장용캡슐), '알비스정'은 또렷함
LOOKUP_TOKENS = (
    ("<p>약품명</p><p>", 1.0), ("알", 0.99), ("비", 0.99), ("스", 1.0), ("정", 1.0), ("</p><p>1정씩3회3일분</p><p>", 1.0),
    ("에", 0.97), ("디", 0.97), ("약", 0.44), ("디", 1.0), ("에", 0.95), ("스", 1.0), ("장", 1.0), ("용", 0.75),
    ("잡", 0.43), ("별", 0.07), (" [정장제]</p><p>1캡슐씩3회3일분</p>", 1.0),
)
LOOKUP_READING = OcrReading(
    lines=["약품명", "알비스정", "1정씩3회3일분", "에디약디에스장용잡별 [정장제]", "1캡슐씩3회3일분"], tokens=LOOKUP_TOKENS
)


def test_search_term_is_longest_well_read_part():
    assert search_term(LOOKUP_READING, "에디약디에스장용잡별") == "디에스장용"
    assert search_term(LOOKUP_READING, "알비스정") == "알비스정"
    # 점수가 없으면 앞 3글자
    assert search_term(OcrReading(lines=[]), "세토펜이압서방정") == "세토펜"


def test_lookup_then_part_match_suggestion_and_not_found():
    catalog = _Catalog({})
    asked: list[list[str]] = []

    def lookup(terms, near=None):
        # 공공 API에서 '디에스장용'으로 찾은 약을 약 데이터에 넣었다고 본다
        asked.append(terms)
        catalog.products.append("메디락디에스장용캡슐")

    res = analyze_envelope(_ReadingOCR(LOOKUP_READING), _Jobs(), catalog, b"", lookup)
    # 못 찾은 '알비스정'은 앞·뒤 한 글자를 뺀 검색어로 한 번 더 찾는다. 흐린 글자 앞의 '에디'로도 찾는다
    assert asked == [["알비스정", "디에스장용", "에디"], ["비스정", "알비스"], ["알비"]]
    albis, medilac = res.drugs
    # 또렷하게 읽었지만 어디에도 없음 → 이름 + '약 데이터에서 찾지 못했어요'
    assert (albis.name, albis.not_found, albis.unclear) == ("알비스정", True, False)
    # 흐린 이름은 가리고, 잘 읽은 부분이 그대로 들어간 약(3개 이하)을 제안
    assert (medilac.name, medilac.unclear, medilac.not_found, medilac.suggestions) == (
        None, True, False, ["메디락디에스장용캡슐"])
    assert medilac.read_text == "에디?디에스장용??"


def test_part_match_skipped_when_too_many():
    # 잘 읽은 부분이 흔한 말이라 들어간 약이 4개 이상이면 제안에 넣지 않는다
    catalog = _Catalog({}, products=[f"가{i}디에스장용정" for i in range(4)])
    res = analyze_envelope(_ReadingOCR(LOOKUP_READING), _Jobs(), catalog, b"")
    assert res.drugs[1].suggestions == []


def test_unit_from_name_form_and_clear_read_unit():
    # 정·캡슐은 이름의 제형 먼저 (OCR이 단위 글자를 자주 틀림)
    assert unit_for("가나캡슐", "정씩") == "캡슐"
    assert unit_for("가나정", "알술박") == "정"
    # 가루약·물약·붙이는 약은 이름으로 (사용자 결정)
    assert unit_for("가나산", "") == "포"
    assert unit_for("가나세립", "") == "포"
    assert unit_for("가나시럽", "") == "mL"
    assert unit_for("가나현탁액", "") == "mL"
    assert unit_for("가나패치", "") == "매"
    # 바르는 약은 비움
    assert unit_for("가나연고", "") is None
    # 물약·가루약은 봉투에 읽힌 단위 글자 먼저 (스틱 포장 시럽 '1포씩'), 봉은 포
    assert unit_for("가나시럽", "포씩") == "포"
    assert unit_for("가나과립", "봉씩") == "포"
    assert unit_for("가나과립", "mL씩") == "mL"
    assert unit_for(None, "mL") == "mL"


def test_liquid_dosage_reads_ml_unit():
    lines = ["약품명", "가나시럽 | 1포씩3회5일분", "다라시럽 | 5mL | 3회 | 5일"]
    drugs = extract_envelope_drugs(lines)
    assert [(d.name, d.amount, d.unit, d.times_per_day, d.days) for d in drugs] == [
        ("가나시럽", "1", "포", 3, 5), ("다라시럽", "5", "mL", 3, 5)]


def test_blurry_read_unit_falls_back_to_name():
    lines = ["약품명", "가나시럽 | 1포씩3회5일분"]
    tokens = (("<td>", 1.0), ("가나시럽", 0.99), ("</td><td>", 1.0), ("1", 0.99), ("포", 0.2),
              ("씩3회5일분", 0.99), ("</td>", 1.0))
    res = analyze_envelope(_ReadingOCR(OcrReading(lines=lines, tokens=tokens)), _Jobs(),
                           _Catalog({"가나시럽": ["가나시럽"]}), b"")
    # 흐린 '포'는 버리고 이름(시럽)으로 mL
    assert (res.drugs[0].amount, res.drugs[0].unit) == ("1", "mL")


def test_suggestion_units_when_unit_unknown():
    # 표의 '세브론랩솔'은 제형을 몰라 단위가 비고, 제안 이름마다 단위를 준다 (고르면 화면이 채움)
    lines = ["투약량 | 횟수 | 일수", "세브론랩솔 | 1.00 | 3 | 1"]
    catalog = _Catalog({"세브론랩솔": ["세브론캡슐", "세브론과립", "세브론연고"]})
    res = analyze_envelope(_ReadingOCR(OcrReading(lines=lines)), _Jobs(), catalog, b"")
    d = res.drugs[0]
    assert (d.name, d.amount, d.unit) == ("세브론랩솔", "1", None)
    assert d.suggestion_units == {"세브론캡슐": "캡슐", "세브론과립": "포"}


def test_no_suggestion_units_when_unit_known():
    lines = ["투약량 | 횟수 | 일수", "가나정 | 1.00 | 3 | 1"]
    res = analyze_envelope(_ReadingOCR(OcrReading(lines=lines)), _Jobs(), _Catalog({"가나정": ["가다정"]}), b"")
    assert (res.drugs[0].unit, res.drugs[0].suggestion_units) == ("정", {})


# 실측 봉투(이름이 칸 폭에 맞춰 '...'으로 잘려 인쇄됨)를 Surya가 읽은 줄의 일부
TRUNCATED_LINES = [
    "약물사진 | 약품명 | 복약안내(부록방/척수/필수) | 주의사항",
    "카두라액스얼셔방정...",
    "흰색 필름코딩정으로... | 혈입강하제 양성전립선 비대에 의한",
    "필름코딩정으로 넘세는... | 빈노, 노실금 치료제: 방광 근육 경련",
    "울트라셋이알세미...",
    "황색의 염형 필름코딩",
    "가스트랙스과립",
]


def test_truncated_names_are_kept_but_descriptions_are_not():
    drugs = extract_envelope_drugs(TRUNCATED_LINES)
    assert [(d.name, d.truncated) for d in drugs] == [
        ("카두라액스얼셔방정", True), ("울트라셋이알세미", True), ("가스트랙스과립", False)]


def test_truncated_name_suggests_up_to_three_starting_names():
    catalog = _Catalog({}, products=[
        "울트라셋이알세미정(트라마돌염산염·아세트아미노펜)", "울트라셋이알세미정50mg", "울트라셋이알세미정75mg",
        "울트라셋이알세미정100mg", "울트라셋정",
    ])
    res = analyze_envelope(_ReadingOCR(OcrReading(lines=["약품명", "울트라셋이알세미..."])), _Jobs(), catalog, b"")
    d = res.drugs[0]
    # 4개 넘게 있어도 가장 비슷한(덧붙은 글자가 적은) 3개까지
    assert (d.name, d.truncated, d.verified, d.not_found) == ("울트라셋이알세미", True, False, False)
    assert d.suggestions == ["울트라셋이알세미정50mg", "울트라셋이알세미정75mg", "울트라셋이알세미정100mg"]


def _ndjson(text: str) -> list[dict]:
    return [json.loads(line) for line in text.splitlines() if line.strip()]


def test_envelope_stream_sends_steps_then_result(client, auth_headers):
    files = {"image": ("envelope.jpg", b"fake-image", "image/jpeg")}
    res = client.post("/api/v1/ocr/envelope/stream", files=files, headers=auth_headers)
    assert res.status_code == 200
    events = _ndjson(res.text)
    # 사진 준비 → 글자 읽기 → 읽은 줄 수 → 약 데이터 찾기 → 정리 → 결과
    assert [(e["type"], e.get("step"), e.get("count")) for e in events[:-1]] == [
        ("step", "prepare", None), ("step", "read", None), ("lines", None, 11),
        ("step", "match", None), ("step", "finish", None)]
    done = events[-1]
    assert done["type"] == "done"
    assert done["result"]["extracted_names"] == ["해열진통정500mg (예시)"]
    # 중간 줄에는 읽은 글자 내용이 없다 (개인정보)
    assert not any("홍길동" in json.dumps(e, ensure_ascii=False) for e in events[:-1])


def test_envelope_stream_sends_names_being_searched(client, auth_headers):
    # 식약처에서 찾는 동안 그 약 이름과 읽은 약의 수를 보낸다. 우리 약 데이터에 있는 약은 빼고, 흐린 글자는 '?'로 가린다 (사용자 결정)
    from app.dependencies import envelope_lookup_dep, envelope_ocr_dep
    from app.main import app
    from app.providers.ocr.base import OcrReading

    reading = OcrReading(
        lines=["환자 홍길동", "약품명", "해열진통정500mg (예시)", "1정씩3회3일분", "없는약이름정", "1정씩3회3일분"],
        tokens=(("환자 홍길동\n약품명\n해열진통정500mg (예시)\n1정씩3회3일분\n없는약이", 0.99), ("름", 0.3), ("정\n1정씩3회3일분", 0.99)),
    )

    class _Ocr(_ReadingOCR):
        def read(self, image, on_progress=None):
            return reading

        def read_larger(self, image, on_start=None):
            on_start()
            return None

    app.dependency_overrides[envelope_ocr_dep] = lambda: _Ocr(None)
    app.dependency_overrides[envelope_lookup_dep] = lambda: lambda terms, near=None: None
    try:
        res = client.post("/api/v1/ocr/envelope/stream",
                          files={"image": ("e.jpg", b"fake-image", "image/jpeg")}, headers=auth_headers)
    finally:
        app.dependency_overrides.pop(envelope_ocr_dep, None)
        app.dependency_overrides.pop(envelope_lookup_dep, None)
    events = _ndjson(res.text)
    assert events[-1]["type"] == "done"
    kinds = [e.get("step") or e["type"] for e in events]
    assert kinds.index("match") < kinds.index("search") < kinds.index("reread")
    assert kinds[kinds.index("reread") + 1] == "search"
    for e in events:
        if e["type"] == "search":
            assert e["names"] == ["없는약이?정"] and e["count"] == 2
    assert not any("홍길동" in json.dumps(e, ensure_ascii=False) for e in events[:-1])


def test_envelope_stream_rejects_non_image_before_streaming(client, auth_headers):
    files = {"image": ("note.txt", b"hello", "text/plain")}
    res = client.post("/api/v1/ocr/envelope/stream", files=files, headers=auth_headers)
    assert res.status_code == 400


def test_envelope_stream_ocr_error_is_last_line(client, auth_headers):
    from app.dependencies import envelope_ocr_dep
    from app.main import app

    class _Down(_ReadingOCR):
        def read(self, image, on_progress=None):
            raise AppError("OCR_UNAVAILABLE", "OCR 서버에 연결할 수 없습니다.", 503)

    app.dependency_overrides[envelope_ocr_dep] = lambda: _Down(None)
    try:
        res = client.post("/api/v1/ocr/envelope/stream",
                          files={"image": ("e.jpg", b"fake-image", "image/jpeg")}, headers=auth_headers)
    finally:
        app.dependency_overrides.pop(envelope_ocr_dep, None)
    events = _ndjson(res.text)
    assert events[0] == {"type": "step", "step": "prepare"}
    assert events[-1]["type"] == "error" and events[-1]["error"]["code"] == "OCR_UNAVAILABLE"


def test_surya_stream_counts_lines_and_keeps_scores():
    pieces = [("<p>가나", -0.01), ("정</p>", -0.02), ("<p>다라", -1.2), ("정</p>", -0.01)]
    body = "".join(
        "data: " + json.dumps({"choices": [{"delta": {"content": t}, "logprobs": {"content": [{"token": t, "logprob": lp}]}}]}) + "\n\n"
        for t, lp in pieces
    ) + "data: [DONE]\n\n"
    seen = {}

    def handler(request: httpx.Request) -> httpx.Response:
        seen.update(json.loads(request.content))
        return httpx.Response(200, text=body, headers={"content-type": "text/event-stream"})

    ocr = SuryaOCR("http://ocr/v1", "m", 5, transport=httpx.MockTransport(handler))
    events = []
    reading = ocr.read(_png(100, 100), lambda kind, count: events.append((kind, count)))
    assert seen["stream"] is True
    assert reading.lines == ["가나정", "다라정"]
    # 점수도 한 번에 받을 때와 같이 모인다
    assert [t for t, _ in reading.tokens] == [t for t, _ in pieces]
    # 줄 수가 늘 때만 알린다 (글자 내용은 알리지 않음)
    assert events == [("read", None), ("lines", 1), ("lines", 2)]


def test_misread_letter_found_by_variant_search():
    # 사진 읽기가 '엑'을 '액'으로 읽었는데 점수가 높아 가려지지 않은 경우 (실측)
    lines = ["투약량 | 횟수 | 일수", "액손SR정 | 1 | 2 | 7"]
    tokens = (("<td>", 1.0), ("액손SR정", 0.99), ("</td><td>1</td><td>2</td><td>7</td>", 1.0))
    catalog = _Catalog({})
    asked: list[list[str]] = []

    def lookup(terms):
        asked.append(terms)
        # 허가정보에서 '손SR정'으로 찾은 약을 넣었다고 본다
        if "손SR정" in terms:
            catalog.products += ["엑손SR정(에페리손염산염)", "에릭손SR정(에페리손염산염)", "세카리손SR정(에페리손염산염)"]

    res = analyze_envelope(_ReadingOCR(OcrReading(lines=lines, tokens=tokens)), _Jobs(), catalog, b"", lookup)
    assert asked == [["액손SR정"], ["손SR정", "액손SR"]]
    d = res.drugs[0]
    # 이름은 바꾸지 않고, 짧은(덧붙은 글자가 적은) 이름부터 제안
    assert (d.name, d.not_found) == ("액손SR정", False)
    assert d.suggestions == ["엑손SR정(에페리손염산염)", "에릭손SR정(에페리손염산염)", "세카리손SR정(에페리손염산염)"]


def test_name_variants():
    from app.services.ocr import name_variants
    assert name_variants("액손SR정") == ["손SR정", "액손SR"]
    assert name_variants("가나") == []


def test_permit_search_skips_cancelled_drugs():
    from app.providers.drug_label.mfds import parse_permit

    def item(name, cancel):
        return {"ITEM_NAME": name, "ITEM_SEQ": name, "CANCEL_NAME": cancel, "EE_DOC_DATA": "근육 경직 완화"}

    data = {"body": {"items": [item("엑손SR정", "정상"), item("은엑손연질캡슐", "유효기간만료"), item("가나정", "취하")]}}
    assert [label.product_name for label in parse_permit(data, active_only=True)] == ["엑손SR정"]
    assert len(parse_permit(data)) == 3


# 제목이 한 칸에 붙어 틀리게 읽히고('부약성 항수 일수'), 숫자 셋이 한 칸에 띄어 읽히고('1 6 3'),
# 약 이름 → (약 종류) 아래에 성분 줄이 있는 봉투 (실측 모양, 이름은 예시)
INGREDIENT_LINES = [
    "김예시 남",
    "약품사진 | 약품명/성분 | 복약안내 | 부약성 항수 일수",
    "해열진통정(예시)",
    "(해열진통제)",
    "예시성분 500mg | 식후에 복용하세요. | 1 3 5",
    "혈당강하서방정5/100-",
    "(당뇨병 치료제)",
    "가나다라성분 5mg",
    "헤로로로임상상정 100mg | 포개기 하세요",
    "식사와 함께 복용하세요. | 1 2 7",
]


def test_spaced_numbers_and_ingredient_lines():
    drugs = [(d.name, d.amount, d.times_per_day, d.days) for d in extract_envelope_drugs(INGREDIENT_LINES)]
    # 숫자 셋을 1회 양·하루 횟수·일수로 읽고, 성분 줄('…정 100mg')은 약 이름으로 보지 않는다
    assert drugs == [("해열진통정(예시)", "1", 3, 5), ("혈당강하서방정5/100", "1", 2, 7)]


def test_ingredient_lines_when_category_closes_with_square_bracket():
    # 약 종류 줄의 닫는 괄호를 ']'로 읽어도 그 아래 성분 줄은 약 이름으로 보지 않는다 (실측: '(1선노별 한 치료제]')
    lines = ["(당뇨병 치료제]" if line == "(당뇨병 치료제)" else line for line in INGREDIENT_LINES]
    assert extract_envelope_drugs(lines) == extract_envelope_drugs(INGREDIENT_LINES)


def test_description_text_is_not_recorded_as_found_drug():
    # '정'으로 끝나도 약 데이터에 없으면 찾은 약으로 기록하지 않는다. not_found로 돌려주고 화면은 보여 주지 않는다 (사용자 결정)
    lines = ["약품명 | 복약안내 | 투약량 횟수 일수", "가나정 | 1 | 3 | 1", "원색 서방정 | 1 | 3 | 1"]
    res = analyze_envelope(_ReadingOCR(OcrReading(lines=lines)), _Jobs(), _Catalog({"가나정": ["가나정"]}), b"")
    assert res.extracted_names == ["가나정"]
    assert [(d.name, d.verified, d.not_found, d.suggestions) for d in res.drugs] == [
        ("가나정", True, False, []), ("원색 서방정", False, True, [])]


def test_name_drops_lead_mark_and_cut_tail():
    # 앞의 비급여 표시와 뒤의 잘린 괄호를 떼고, 찾을 때는 복합제 함량('10/5mg')도 뗀다 (사용자 결정)
    from app.services.ocr import _name_from_cell, _whole_name, name_variants

    assert _name_from_cell("▶비)푸링정") == _name_from_cell("(비)푸링정") == "푸링정"
    name = _name_from_cell("▶다진서방정10/5mg_(1정")
    assert name == "다진서방정10/5mg"
    assert "진서방정" in name_variants(_whole_name(name))
    # 짝이 맞는 괄호는 그대로
    assert _name_from_cell("코푸시럽(0.2g,3mg)") == "코푸시럽(0.2g,3mg)"


def _blurry_pair(first: str, again: str, low: str):
    # 처음엔 first로, 크게 다시 읽으면 again으로 읽는다. low 글자는 흐림(0.2)
    def reading(name):
        return OcrReading(lines=["약품명", name], tokens=tuple((c, 0.2 if c in low else 0.99) for c in "약품명\n" + name))

    class _Ocr(_ReadingOCR):
        def read_larger(self, image, on_start=None):
            return reading(again)

    return _Ocr(reading(first))


def test_one_blurry_letter_becomes_blank():
    # 실측: '푸링정'을 처음엔 '부팅정', 크게 읽으면 '푸밍정'('밍'이 흐림) → '푸○정'인 약이 하나뿐이면 제안 (사용자 결정)
    def run(added):
        catalog, asked = _Catalog({}), []

        def lookup(terms, near=None):
            asked.append((terms, near))
            if near and "푸" in near:
                catalog.products += added

        return analyze_envelope(_blurry_pair("부팅정", "푸밍정", "부밍"), _Jobs(), catalog, b"", lookup).drugs[0], asked

    drug, asked = run(["푸링정(예시성분)", "푸링세미정", "푸로작정"])
    assert drug.suggestions == ["푸링정(예시성분)"] and not drug.verified
    assert any(near and near["푸"][0].pattern == "푸.정" for _, near in asked if near and "푸" in near)
    # 맞는 약이 4개 이상이면 어느 약인지 알 수 없어 제안하지 않는다
    assert run(["푸가정", "푸나정", "푸다정", "푸라정"])[0].suggestions == []


def test_dispense_date_prefers_receipt():
    from app.services.ocr import find_dispense_date

    lines = ["김예시 님", "조제일 2020.02.07 · 조제약사 예시", "약제비 계산서·영수증", "조 제 일 자 | 2020.02.13"]
    assert find_dispense_date(OcrReading(lines=lines)) == "20200213"
    # 영수증이 없으면 봉투의 날짜, 없는 날짜·날짜가 없으면 None
    assert find_dispense_date(OcrReading(lines=lines[:2])) == "20200207"
    assert find_dispense_date(OcrReading(lines=["조제일자: 2020.13.40"])) is None
    assert find_dispense_date(OcrReading(lines=["약품명"])) is None


def test_edited_name_verified_suggested_or_not_found():
    # 직접 고친 이름: 똑같은 약이 있으면 확인됨 (공공 API는 부르지 않음)
    asked: list[list[str]] = []
    catalog = _Catalog({"가나정": ["가나정"]})
    res = check_edited_name(catalog, " 가나정 ", lambda terms: asked.append(terms))
    assert (res.name, res.verified, res.suggestions, res.not_found, asked) == ("가나정", True, [], False, [])

    # 없으면 공공 API에서 찾아 넣고, 이름이 그대로 들어간 약(3개 이하)을 제안. 단위도 함께
    catalog = _Catalog({})

    def lookup(terms):
        asked.append(terms)
        catalog.products.append("세브론캡슐")

    res = check_edited_name(catalog, "세브론 (진해거담제)", lookup)
    assert asked == [["세브론"]]
    assert (res.verified, res.suggestions, res.suggestion_units, res.not_found) == (
        False, ["세브론캡슐"], {"세브론캡슐": "캡슐"}, False)

    # 그래도 없으면 앞·뒤 한 글자 뺀 검색어로 한 번 더, 아무것도 없으면 '현재 허가 목록에 없는 약'
    asked.clear()
    res = check_edited_name(_Catalog({}), "알비스정", lambda terms: asked.append(terms))
    assert asked == [["알비스정"], ["비스정", "알비스"]]
    assert (res.verified, res.suggestions, res.not_found) == (False, [], True)


def test_edited_name_route(client, auth_headers):
    res = client.post("/api/v1/ocr/envelope/check-name", json={"name": "없는약이름정"}, headers=auth_headers)
    body = assert_ok(res)
    assert body["name"] == "없는약이름정"
    assert set(body) >= {"verified", "suggestions", "suggestion_units", "not_found"}
    assert_error(client.post("/api/v1/ocr/envelope/check-name", json={"name": ""}, headers=auth_headers), 422, "VALIDATION_ERROR")


def test_repeated_name_lines_and_spaced_capsule():
    """Surya가 칸 이름을 두 번씩 읽고 '캡슐'을 '캡 술'로 읽어도 약 5개를 한 번씩 찾는다 (실측: 서울베스트의원 봉투)."""
    lines = [
        "(기침약)", "임부|레드로피정", "임부|레드로피정", "흰색 정제 (실온보관)",
        "(가래제거약)", "뮤카란캡 술200 mg", "흰색 경질캡 술 (실온보관)",
        "(해열진통제)", "타이레 놀8시간이알서방정", "타이레 놀8시간이알서방정", "흰색 서방정 (실온보관)",
        "애니코프캡 술300 mg", "애니코프캡 술300 mg", "노랑/백색 경질캡 술 (실온보관)",
        "베아티린정", "베아티린정", "흰색 정제 (차광실온보관)",
    ]
    drugs = extract_envelope_drugs(lines)
    assert [d.name for d in drugs] == [
        "레드로피정", "뮤카란캡 술200 mg", "타이레 놀8시간이알서방정", "애니코프캡 술300 mg", "베아티린정",
    ]
    assert drugs[1].amount is None and unit_for("뮤카란캡 술200 mg", "") == "캡슐"


def test_labeled_dosage_before_or_after_name_and_cut_strength():
    """'1회투약량 1 / 1일투여횟수 3 총투약일수 3'을 읽고, 이름보다 먼저 읽혀도 다음 이름에 붙인다.
    잘린 함량('500밀')과 괄호 속 쉼표('(0.2g,3mg)')가 있어도 이름으로 본다 (실측)."""
    lines = [
        "약품명 약품사진 복약안내",
        "*타이레놀이알서방정", "1회투약량 1", "1일투여횟수 3 충투약일수 3", "흰색 서방정",
        "(헤얼진통제)", "실온보관",
        "1회투약량 1", "1일투여횟수 3 충투약일수 3", "유테란캡셀200밀리그램", "흰색 경질캡슐",
        "*중근당아목시실린캡슐500밀", "1회투약량 1", "1일투여횟수 3 충투약일수 2",
        "주홍/황색 경질캡슐", "실온보관",
        "1회투약량 2", "1일투여횟수 3 충투약일수 3", "*코푸시럽_(0.2g,3mg)", "적색 시럽제",
    ]
    drugs = extract_envelope_drugs(lines)
    assert [(d.name, d.amount, d.times_per_day, d.days) for d in drugs] == [
        ("타이레놀이알서방정", "1", 3, 3),
        ("유테란캡셀200밀리그램", "1", 3, 3),
        ("중근당아목시실린캡슐500밀", "1", 3, 2),
        ("코푸시럽(0.2g,3mg)", "2", 3, 3),
    ]


def test_dosage_header_without_cell_marks():
    # 실측(줄인 사진): 제목의 '|'가 빠져 표까지 영수증으로 보고 약이 0개였다
    from app.services.ocr import extract_envelope_drugs

    drugs = extract_envelope_drugs([
        "약제비 계산서. 영수증 (별지제11호 사색)",
        "약 제 비 출 액 | 22,310",
        "투약량 횟수 일수",
        "세레메드캡슬 100mg | 1 2 7",
        "라베 졸정 10mg | 1 2 7",
        "노랑색 장용정 (실은보관)",
    ])
    assert [(d.name, d.amount, d.times_per_day, d.days) for d in drugs] == [
        ("세레메드캡슬 100mg", "1", 2, 7), ("라베 졸정 10mg", "1", 2, 7)]


def test_misread_form_searches_by_name_only():
    # 실측: '캡슐'을 '칼셀'로 또렷하게 읽음 → 이름('뮤테란')만으로 DB·공공 API에서 찾는다 (사용자 결정)
    from app.services.ocr import check_edited_name, name_stem, name_variants

    assert name_stem("뮤테란칼셀") == "뮤테란"
    # 제형을 제대로 읽었거나 너무 짧으면 떼지 않는다
    assert [name_stem(t) for t in ("뮤테란", "뮤테란캡슐", "아세락캅셀", "타이레놀정", "타론칼셀")] == [None] * 5
    assert "테란" in name_variants("유테란칼셀")  # 앞 글자까지 틀리게 읽었을 때

    class Catalog:
        names: list[str] = []

        def search_drugs(self, kind, query):
            return []

        def similar_names(self, kind, name, limit):
            return []

        def names_containing(self, kind, part, limit):
            return [n for n in self.names if part in n][:limit]

        def names_starting(self, kind, prefix, limit):
            return [n for n in self.names if n.startswith(prefix)][:limit]

        def names_by_letters(self, kind, name, limit):
            return closest_by_letters(name, self.names, limit)

    catalog, asked = Catalog(), []

    def lookup(terms):
        asked.extend(terms)
        if "뮤테란" in terms:  # 공공 API에서 찾아 저장됨
            catalog.names = ["뮤테란캡슐100밀리그램(아세틸시스테인)", "뮤테란캡슐200밀리그램(아세틸시스테인)"]

    lines = ["뮤테란칼셀200mg", "1캡슐씩3회7일분"]
    tokens = tuple((ch, 0.99) for ch in "\n".join(lines))
    drug = analyze_envelope(_ReadingOCR(OcrReading(lines=lines, tokens=tokens)), _Jobs(), catalog, b"", lookup).drugs[0]
    assert asked == ["뮤테란칼셀", "뮤테란"]  # 찾았으므로 앞·뒤 글자를 빼고 또 찾지 않는다
    assert drug.suggestions[0] == "뮤테란캡슐200밀리그램(아세틸시스테인)"  # 함량이 같은 약 먼저
    assert not drug.not_found and not drug.verified
    assert check_edited_name(catalog, "뮤테란칼셀200mg", lookup).suggestions[0] == "뮤테란캡슐200밀리그램(아세틸시스테인)"


def _reading(*lines):
    return OcrReading(lines=list(lines), tokens=tuple((ch, 0.99) for ch in "\n".join(lines)))


AXADIN = "액사딘캡슐150㎎(니자티딘)(수출명:비액사딘캡슐150밀리그람)"


def test_two_wrong_letters_found_by_splitting_letters():
    """'액사딘'을 '역사던'으로 또렷하게 읽어도 자음·모음으로 견줘 제안한다. 함량·제형이 다른 약은 넣지 않는다."""
    assert closest_by_letters("역사던캡슐150mg", [AXADIN, "액사딘캡슐300㎎", "액사딘정150mg", "아스테란캡슐"], 3) == [AXADIN]
    assert closest_by_letters("알비스정", ["알리코프정", "알레바정", "아로베스트정"], 3) == []
    ocr = _ReadingOCR(_reading("역사던캡슐150mg", "1캡슐씩2회7일분"))
    drug = analyze_envelope(ocr, _Jobs(), _Catalog({}, [AXADIN]), b"").drugs[0]
    assert (drug.name, drug.suggestions, drug.not_found) == ("역사던캡슐150mg", [AXADIN], False)
    assert ocr.reread == 0  # 찾았으면 다시 읽지 않는다


def test_missing_drug_is_read_again_larger_then_db_and_api():
    """DB에 없으면 사진을 크게 다시 읽은 이름으로 공공 API까지 찾는다. 실제로 있는 약만 제안하고 이름은 바꾸지 않는다."""
    catalog, asked, steps = _Catalog({}), [], []

    def lookup(terms, near=None):
        asked.append(terms)
        if "액사딘캡슐" in terms:
            catalog.products.append(AXADIN)

    class Ocr(_ReadingOCR):
        def read(self, image, on_progress=None):
            return self.reading

    # 처음 읽은 이름에 흐린 글자('던')가 있어야 다시 읽는다 (사용자 결정)
    lines = ["역사던캡슐150mg", "1캡슐씩2회7일분"]
    first = OcrReading(lines=lines, tokens=tuple((ch, 0.4 if ch == "던" else 0.99) for ch in "\n".join(lines)))
    # 다시 읽은 글자는 맞아도 점수가 낮을 수 있다 (실측)
    larger = OcrReading(lines=["액사딘캡슐150mg"], tokens=(("액", 0.55), ("사딘", 0.9), ("캡", 0.19), ("슐150mg", 0.8)))
    ocr = Ocr(first, larger)
    drug = analyze_envelope(ocr, _Jobs(), catalog, b"", lookup, lambda kind, n: steps.append(kind)).drugs[0]
    # 흐린 글자가 있는 이름은 지금처럼 '읽을 수 없음'으로 가리고 제안만 보여 준다
    assert (drug.name, drug.unclear, drug.suggestions, drug.not_found) == (None, True, [AXADIN], False)
    assert asked[-1] == ["액사딘캡슐", "액사딘"] and steps == ["prepare", "match", "reread", "finish"]
    # 다시 읽어도 없으면 처음 결과 그대로
    drug = analyze_envelope(Ocr(first, _reading("전혀다른시럽")), _Jobs(), _Catalog({}), b"", lambda terms, near=None: None).drugs[0]
    assert drug.unclear and not drug.suggestions


def test_clear_missing_name_is_not_read_again():
    """또렷하게 읽은 이름은 DB·식약처에 없어도 크게 다시 읽지 않는다 — 다시 읽어도 같은 글자라서 (사용자 결정).

    실측(사진 23장): 또렷한 이름 2개('에디약디에스장용잡벨' 1.0, '비누 아이포티어스플러스점안액' 0.99)를 다시 읽어 53.7초를 쓰고 찾은 약 0개.
    """
    ocr = _ReadingOCR(_reading("역사던캡슐150mg", "1캡슐씩2회7일분"), _reading("액사딘캡슐150mg"))
    drug = analyze_envelope(ocr, _Jobs(), _Catalog({}), b"", lambda terms, near=None: None).drugs[0]
    assert ocr.reread == 0 and drug.not_found
    # 점수가 없어 흐린지 알 수 없으면 예전처럼 다시 읽는다
    ocr = _ReadingOCR(OcrReading(lines=["역사던캡슐150mg", "1캡슐씩2회7일분"]), None)
    analyze_envelope(ocr, _Jobs(), _Catalog({}), b"", lambda terms, near=None: None)
    assert ocr.reread == 1


def test_surya_rereads_only_when_image_can_grow():
    sizes = []

    def handler(request):
        url = json.loads(request.content)["messages"][0]["content"][0]["image_url"]["url"]
        sizes.append(Image.open(io.BytesIO(base64.b64decode(url.split(",")[1]))).width)
        return httpx.Response(200, json={"choices": [{"message": {"content": "<p>가나정</p>"}}]})

    ocr = SuryaOCR("http://x/v1", "m", 5, httpx.MockTransport(handler))
    assert ocr.read_larger(_png(479, 300)).lines == ["가나정"] and sizes[0] > 1900
    assert ocr.read_larger(_png(2400, 1500)) is None and len(sizes) == 1


def test_old_capsule_spelling_is_searched_as_capsule_too():
    """봉투의 '캅셀'을 바르게 읽어도 공공 데이터에는 '캡슐'로 있어 두 이름으로 찾는다."""
    catalog, asked = _Catalog({}), []

    def lookup(terms):
        asked.append(terms)
        if "뮤테란캡슐" in terms:
            catalog.products.append("뮤테란캡슐200밀리그램(아세틸시스테인)")

    res = check_edited_name(catalog, "뮤테란캅셀200mg", lookup)
    assert asked[0] == ["뮤테란캅셀", "뮤테란캡슐"]
    assert res.suggestions == ["뮤테란캡슐200밀리그램(아세틸시스테인)"] and not res.not_found


# ---------- 허가가 끝난 약·확인 실패·없던 글자가 끼어든 약 (사용자 결정, 실측: 알비스정 → 알비스톨정) ----------

NEBI = "알비스톨정5밀리그램(네비보롤염산염)"


def _permit_lookup(answered=(), cancelled=()):
    """조회 함수 흉내: 부른 검색어 중 answered에 있는 것만 허가정보가 답한다."""
    from app.providers.drug_label.base import PermitReport

    def lookup(terms, near=None):
        lookup.asked.append(terms)
        lookup.report.answered |= set(terms) & set(answered)
        if set(terms) & set(answered):
            lookup.report.cancelled = list(cancelled)

    lookup.asked, lookup.report = [], PermitReport()
    return lookup


def _albis(lookup, catalog=None, ocr=None):
    ocr = ocr or _ReadingOCR(_reading("알비스정", "1정씩3회3일분"))
    catalog = catalog or _Catalog({"알비스정": [NEBI]}, [NEBI])
    return analyze_envelope(ocr, _Jobs(), catalog, b"", lookup).drugs[0]


def test_cancelled_permit_is_told_and_no_other_drug_suggested():
    from app.providers.drug_label.base import CancelledPermit

    cancelled = [CancelledPermit("리알비스정", "유효기간만료", "20240805"), CancelledPermit("알비스정", "취하", "20240207")]
    lookup = _permit_lookup(["알비스정"], cancelled)
    ocr = _ReadingOCR(_reading("알비스정", "1정씩3회3일분"))
    d = _albis(lookup, ocr=ocr)
    assert (d.name, d.cancelled, d.cancelled_date) == ("알비스정", "취하", "20240207")
    assert (d.verified, d.suggestions, d.not_found, d.lookup_failed) == (False, [], False, False)
    # 앞·뒤 글자를 뺀 검색어로 또 찾지도, 사진을 크게 다시 읽지도 않는다
    assert lookup.asked == [["알비스정"]] and ocr.reread == 0
    res = check_edited_name(_Catalog({}, [NEBI]), "알비스정", _permit_lookup(["알비스정"], cancelled))
    assert (res.cancelled, res.cancelled_date, res.suggestions, res.not_found) == ("취하", "20240207", [], False)


def test_same_name_with_living_permit_stays_verified():
    from app.providers.drug_label.base import CancelledPermit

    d = _albis(_permit_lookup(["알비스정"], [CancelledPermit("알비스정", "취하", None)]), _Catalog({"알비스정": ["알비스정"]}))
    assert d.verified and d.cancelled is None


def test_lookup_failure_is_not_called_missing():
    # 허가정보가 답했는데 없으면 '허가 목록에 없는 약', 답하지 않았으면 '확인하지 못했어요'
    d = _albis(_permit_lookup(["알비스정"]))
    assert (d.not_found, d.lookup_failed, d.suggestions) == (True, False, [])
    d = _albis(_permit_lookup())
    assert (d.not_found, d.lookup_failed, d.suggestions) == (False, True, [])
    res = check_edited_name(_Catalog({}, []), "알비스정", _permit_lookup())
    assert (res.not_found, res.lookup_failed) == (False, True)


def test_inserted_letters_mean_other_drug():
    from app.repositories.drugs import has_inserted_letters

    assert has_inserted_letters("알비스정", NEBI) and has_inserted_letters("가다정", "가나다정")
    for read, product in [
        ("역사던캡슐150mg", AXADIN), ("뮤테란칼셀200mg", "뮤테란캡슐200밀리그램"), ("알비스정", "알비스정150밀리그램"),
        ("디아제팜정", "삼진디아제팜정2밀리그람"), ("세브론랩솔", "세브론캡슐(아세틸시스테인)"), ("액손SR정", "엑손SR정"),
    ]:
        assert not has_inserted_letters(read, product), (read, product)


def test_permit_search_returns_cancelled_names_and_none_on_failure():
    import httpx
    from app.providers.drug_label.mfds import MfdsDrugLabel

    def item(name, state, day):
        return {"ITEM_NAME": name, "ITEM_SEQ": name, "CANCEL_NAME": state, "CANCEL_DATE": day, "EE_DOC_DATA": "효능"}

    body = {"body": {"items": [item("알비스정", "취하", "20240207"), item("알비스타정", "정상", None)]}}

    def search(handler):
        return MfdsDrugLabel("http://e", "http://p", "key", 1, httpx.MockTransport(handler)).search_permit("알비스", 10)

    found = search(lambda request: httpx.Response(200, json=body))
    assert [x.product_name for x in found.labels] == ["알비스타정"]
    assert [(c.product_name, c.state, c.date) for c in found.cancelled] == [("알비스정", "취하", "20240207")]
    assert search(lambda request: httpx.Response(500)) is None


def test_retry_uses_whole_name_with_unclear_letters():
    # '모'를 '오'로 틀리게(점수 높음), '톤'은 흐리게 읽음 → 흐린 글자도 넣은 이름에서 앞 글자를 빼 '티리톤정'으로 찾는다 (사용자 결정)
    from app.providers.ocr.base import OcrReading
    from app.services.ocr import analyze_envelope

    lines = ["약품명", "오티리톤정", "1정씩3회3일분"]
    reading = OcrReading(lines=lines, tokens=(("약품명\n오티리", 0.9), ("톤", 0.4), ("정\n1정씩3회3일분", 0.99)))
    asked, names = [], []

    class Ocr:
        def read(self, image, progress=None):
            return reading

        def read_larger(self, image, on_start=None):
            raise AssertionError("제안이 있으면 크게 다시 읽지 않는다")

    class Jobs:
        def save(self, job):
            pass

    class Catalog:
        def similar_names(self, kind, name, limit):
            return []

        def names_containing(self, kind, part, limit):
            return [n for n in names if part in n][:limit]

        def names_starting(self, kind, prefix, limit):
            return [n for n in names if n.startswith(prefix)][:limit]

        def names_by_letters(self, kind, name, limit):
            return []

    def lookup(terms):
        asked.append(terms)
        if any(t in "모티리톤정" for t in terms):
            names.append("모티리톤정")

    [d] = analyze_envelope(Ocr(), Jobs(), Catalog(), b"", lookup).drugs
    assert asked == [["오티리"], ["티리톤정", "오티리톤"]]
    assert d.unclear and d.read_text == "오티리?정" and d.suggestions == ["모티리톤정"]


def test_clear_front_letters_are_used_too():
    # 가장 긴 '시스로마이신정'뿐 아니라 또렷한 앞글자 '동광'으로도 찾고, 앞글자가 다른 약은 제안하지 않는다 (사용자 결정)
    from app.providers.ocr.base import OcrReading
    from app.services.ocr import analyze_envelope, front_part

    reading = OcrReading(
        lines=["약품명", "동광복시스로마이신정", "1정씩3회1일분"],
        tokens=(("약품명\n동광", 0.95), ("복", 0.4), ("시스로마이신정\n1정씩3회1일분", 0.99)),
    )
    asked, names = [], []

    class Ocr:
        def read(self, image, progress=None):
            return reading

        def read_larger(self, image, on_start=None):
            raise AssertionError("제안이 있으면 크게 다시 읽지 않는다")

    class Jobs:
        def save(self, job):
            pass

    class Catalog:
        def similar_names(self, kind, name, limit):
            return []

        def names_containing(self, kind, part, limit):
            return [n for n in names if part in n][:limit]

        def names_starting(self, kind, prefix, limit):
            return [n for n in names if n.startswith(prefix)][:limit]

        def names_by_letters(self, kind, name, limit):
            return []

    def analyze(found):
        asked.clear()
        names[:] = []

        def lookup(terms, near=None):
            asked.append((terms, near))
            names[:] = found

        return analyze_envelope(Ocr(), Jobs(), Catalog(), b"", lookup).drugs[0]

    other = "제이알록시스로마이신정(록시트로마이신)"
    d = analyze([other, "동광클래리트로마이신정", "동광록시트로마이신정"])
    assert asked == [(["시스로마이신정", "동광"], {"동광": ["동광복시스로마이신정"]})]
    assert d.unclear and not d.verified and d.suggestions == ["동광록시트로마이신정"]
    # 앞글자로 시작하는 닮은 약이 없으면 지금처럼 제안한다
    assert analyze([other, "동광피타바스타틴정"]).suggestions == [other]

    clear = OcrReading(lines=["라니스정"], tokens=(("라니스정", 0.99),))
    assert front_part(clear, "라니스정") is None


def test_clear_but_missing_name_is_searched_by_first_two_letters():
    # 또렷하게 읽었는데 어디에도 없는 이름은 틀리게 읽은 것 — 앞 두 글자로 한 번 더 찾는다 (사용자 결정)
    # 실측: '라베졸정10mg'을 '라베종정 10mg'(네 글자 모두 0.99)으로 읽어 '라베종정'·'베종정'·'라베종' 모두 0건
    from app.providers.ocr.base import OcrReading
    from app.services.ocr import analyze_envelope

    reading = OcrReading(
        lines=["약품명 및 용량 | 투약량 | 횟수 | 일수", "라베종정 10mg | 1 | 2 | 7"],
        tokens=(("약품명 및 용량 | 투약량 | 횟수 | 일수\n라베종정 10mg | 1 | 2 | 7", 0.99),),
    )
    asked, names = [], []

    class Ocr:
        def read(self, image, progress=None):
            return reading

        def read_larger(self, image, on_start=None):
            raise AssertionError("제안이 있으면 크게 다시 읽지 않는다")

    class Jobs:
        def save(self, job):
            pass

    class Catalog:
        def similar_names(self, kind, name, limit):
            return []

        def names_containing(self, kind, part, limit):
            return [n for n in names if part in n][:limit]

        def names_starting(self, kind, prefix, limit):
            return [n for n in names if n.startswith(prefix)][:limit]

        def names_by_letters(self, kind, name, limit):
            return []

    def lookup(terms, near=None):
        asked.append((terms, near))
        if near and "라베" in near:
            names[:] = ["라베졸정10mg(라베프라졸나트륨)", "라베프라졸정20mg"]

    [d] = analyze_envelope(Ocr(), Jobs(), Catalog(), b"", lookup).drugs
    assert asked[-1] == (["라베"], {"라베": ["라베종정 10mg"]})
    # 이름 전체가 많이 닮은 약만 제안하고, 읽은 이름은 바꾸지 않는다
    assert d.name == "라베종정 10mg" and not d.verified and d.suggestions == ["라베졸정10mg(라베프라졸나트륨)"]


def test_lookup_asks_permit_then_dur_then_e_drug(monkeypatch):
    # 검색어마다 허가정보 → DUR → e약은요. 앞에서 찾았으면 다음은 부르지 않고, 실패하면 다음으로 간다 (사용자 결정)
    from types import SimpleNamespace

    import app.dependencies as dep
    from app.providers.drug_label.base import CancelledPermit
    from app.services.drug_loader import FetchedDrug, NameApi

    asked: dict[str, list[str]] = {}
    has = {
        "허가": {"가나정"}, dep.DUR_SOURCE: {"다라정", "실패정", "취하정"}, dep.E_DRUG_SOURCE: {"마바정"},
    }

    def drug(name):
        return FetchedDrug(item_code=name, product_name=name, company_name=None, image_url=None, updated_at=None, sections=[])

    class Api:
        def __init__(self, source):
            self.source = source

        def search_by_name(self, name, limit=0):
            asked.setdefault(name, []).append(self.source)
            return [drug(name)] if name in has[self.source] else []

    class Permit:
        def search_permit(self, name, limit):
            asked.setdefault(name, []).append("허가")
            if name == "실패정":
                return None
            ended = [CancelledPermit(product_name="취하정(성분)", state="취하", date=None)] if name == "취하정" else []
            return SimpleNamespace(labels=[name] if name in has["허가"] else [], cancelled=ended)

    settings = SimpleNamespace(
        drug_permit_api_url="x", data_go_kr_api_key="x", is_mock=lambda part: part == "embedding")
    monkeypatch.setattr(dep, "_name_apis", lambda s: {"human": [
        NameApi(Api(dep.E_DRUG_SOURCE), dep.E_DRUG_SOURCE, "human"), NameApi(Api(dep.DUR_SOURCE), dep.DUR_SOURCE, "human")]})
    monkeypatch.setattr(dep.factory, "make_permit_search", lambda s: Permit())
    monkeypatch.setattr(dep.drug_loader, "LabelNameSearch", lambda search: SimpleNamespace(
        search_by_name=lambda name, limit: [drug(n) for n in search(name, limit)]))
    monkeypatch.setattr(dep, "db_session_dep", lambda: iter([SimpleNamespace(rollback=lambda: None)]))
    monkeypatch.setattr(dep, "SqlDrugsRepository", lambda session: None)
    saved = []
    monkeypatch.setattr(dep.drug_loader, "save_fetched", lambda na, found, repo: (saved.extend(d.product_name for d in found), []))

    lookup = next(dep.envelope_lookup_dep(None, settings))
    lookup(["가나정", "다라정", "마바정", "없는정", "실패정", "취하정"])
    dur, e_drug = dep.DUR_SOURCE, dep.E_DRUG_SOURCE
    assert asked == {
        "가나정": ["허가"], "다라정": ["허가", dur], "마바정": ["허가", dur, e_drug], "없는정": ["허가", dur, e_drug],
        "실패정": ["허가", dur], "취하정": ["허가"],
    }
    assert sorted(saved) == ["가나정", "다라정", "마바정", "실패정"]
    assert "실패정" not in lookup.report.answered and "없는정" in lookup.report.answered

    # 시간이 모자라면 report에 남긴다 (다 찾아보지 못했으니 '없는 약'이라고 하지 않게)
    assert not lookup.report.timed_out
    monkeypatch.setattr(dep, "ENVELOPE_API_WAIT", 0)
    late = next(dep.envelope_lookup_dep(None, settings))
    late(["늦은정"])
    assert late.report.timed_out


def test_timed_out_lookup_is_not_called_unlisted():
    lookup = _permit_lookup(["알비스정"])
    assert _albis(lookup, _Catalog({}, [])).not_found
    lookup.report.timed_out = True
    d = _albis(lookup, _Catalog({}, []))
    assert d.lookup_failed and not d.not_found


# ─── 분석한 사진 저장 (2026-12-29) ───


def test_envelope_needs_health_consent(client):
    # 동의 없이는 사진을 읽지 않는다 (OCR 전에 403). auth_headers를 쓰지 않아 자동 동의가 붙지 않게 직접 가입한다
    from app.dependencies import consents_repo_dep, users_repo_dep
    from app.main import app
    from app.repositories.consents import InMemoryConsentsRepository
    from app.repositories.users import InMemoryUsersRepository

    # 덮어쓴 의존성은 client 픽스처가 끝날 때 모두 되돌린다
    users = InMemoryUsersRepository()
    app.dependency_overrides[users_repo_dep] = lambda: users
    app.dependency_overrides[consents_repo_dep] = lambda: InMemoryConsentsRepository()
    client.post("/api/v1/auth/signup", json={"login_id": "noconsent", "password": "hongpass-2026"})
    token = client.post("/api/v1/auth/login", json={"login_id": "noconsent", "password": "hongpass-2026"}).json()["access_token"]
    headers = {"Authorization": f"Bearer {token}"}
    files = {"image": ("envelope.png", _png(800, 600), "image/png")}
    assert_error(client.post("/api/v1/ocr/envelope", files=files, headers=headers), 403, "CONSENT_REQUIRED")
    assert_error(client.post("/api/v1/ocr/envelope/stream", files=files, headers=headers), 403, "CONSENT_REQUIRED")


def test_envelope_saves_shrunk_photo(client, auth_headers, health_consent):
    files = {"image": ("envelope.png", _png(3000, 2000), "image/png")}
    assert_ok(client.post("/api/v1/ocr/envelope", files=files, headers=auth_headers))
    assert len(health_consent._items) == 1
    _, kind, data, mime = health_consent._items[0]
    assert kind == "envelope" and mime == "image/jpeg"
    with Image.open(io.BytesIO(data)) as img:
        assert max(img.size) == 1600  # 원본(3000px)이 아니라 줄인 사진


def test_envelope_stream_saves_photo_when_done(client, auth_headers, health_consent):
    files = {"image": ("envelope.png", _png(800, 600), "image/png")}
    res = client.post("/api/v1/ocr/envelope/stream", files=files, headers=auth_headers)
    assert '"type":"done"' in res.text
    assert [p[1] for p in health_consent._items] == ["envelope"]


def test_withdraw_consent_deletes_analysis_photos(client, auth_headers, health_consent):
    files = {"image": ("envelope.png", _png(800, 600), "image/png")}
    assert_ok(client.post("/api/v1/ocr/envelope", files=files, headers=auth_headers))
    body = assert_ok(client.delete("/api/v1/consents/health_info", headers=auth_headers))
    assert body["deleted_analysis_photos"] == 1 and health_consent._items == []


@pytest.mark.parametrize(
    ("model", "prompt"),
    [("datalab-to/surya-ocr-2.5", surya.PROMPT), ("qwen35-envelope", surya.ENVELOPE_LORA_PROMPT)],
)
def test_prompt_follows_ocr_model(model, prompt):
    """약 봉투 어댑터에는 어댑터가 학습한 지시문을, Surya에는 Surya 지시문을 보낸다 (사용자 결정 2026-12-31)."""
    sent = []

    def handler(request: httpx.Request) -> httpx.Response:
        sent.append(json.loads(request.content)["messages"][0]["content"][1]["text"])
        return httpx.Response(200, json={"choices": [{"message": {"content": "타론정|1정|3회|5일|없음"}}]})

    buf = io.BytesIO()
    Image.new("RGB", (100, 100), "white").save(buf, format="PNG")
    reading = surya.SuryaOCR("http://ocr/v1", model, 5, httpx.MockTransport(handler)).read(buf.getvalue())
    assert sent == [prompt]
    drug = extract_envelope_drugs(reading.lines)[0]
    assert (drug.name, drug.amount, drug.times_per_day, drug.days) == ("타론정", "1", 3, 5)
