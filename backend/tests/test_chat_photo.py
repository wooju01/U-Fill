"""F07 채팅 사진 첨부: 사진에서 약 이름을 찾고 실제 약인지 확인한다 (mock OCR)."""

from app.providers.drug_label.base import DrugLabel, DrugLabelProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.mock import MockPublicDataClient
from app.providers.web_search.base import NameSuggestion, WebSearchProvider
from app.services.chat_photo import ask_name, drug_name_candidates, find_photo_drugs, same_name
from tests.conftest import assert_error, assert_ok

IMAGE = {"image": ("envelope.jpg", b"fake-image", "image/jpeg")}


def test_candidates_cut_dose_and_skip_non_drug_lines():
    lines = [
        "예시약국 복약안내",
        "환자 성명 홍길동",
        "타이레놀정500mg 1일 3회",
        "판콜에이내복액 30ml",
        "프라네어캡슐(프란루카스트수화물) 1일 2회",
        "식후 30분",
        "아침 저녁",
        "타이레놀정500mg 1일 3회",  # 같은 약은 한 번만
    ]
    assert drug_name_candidates(lines) == ["타이레놀정", "판콜에이내복액", "프라네어캡슐"]


def test_same_name_requires_prefix_match():
    assert same_name("타이레놀정", "타이레놀정500밀리그람(아세트아미노펜)")
    assert same_name("항응고정", "항응고정 (예시)")
    # 비슷하기만 한 다른 약은 같은 약으로 보지 않는다 (사용자가 확인)
    assert not same_name("타이레놀정", "어린이타이레놀정80밀리그람")
    assert not same_name("소염진퉁정", "소염진통정 (예시)")


def test_ask_name_drops_ingredient_in_parentheses():
    assert ask_name("프라네어캡슐(프란루카스트수화물)") == "프라네어캡슐"


def test_chat_photo_confirms_and_flags_misread(client, auth_headers):
    body = assert_ok(client.post("/api/v1/chat/photo", files=IMAGE, headers=auth_headers))
    drugs = {d["text"]: d for d in body["drugs"]}
    # mock 약 봉투: 해열진통정·항응고정은 우리 약 정보로 확인, '소염진퉁정'(잘못 읽음)은 확인 필요
    assert list(drugs) == ["해열진통정", "항응고정", "소염진퉁정"]
    assert drugs["해열진통정"]["confirmed"] and drugs["해열진통정"]["name"] == "해열진통정 500mg (예시)"
    assert drugs["해열진통정"]["source"] == "우리 약 정보"
    assert drugs["소염진퉁정"]["confirmed"] is False and drugs["소염진퉁정"]["name"] is None


def test_chat_photo_rejects_non_image(client, auth_headers):
    files = {"image": ("a.txt", b"hello", "text/plain")}
    assert_error(client.post("/api/v1/chat/photo", files=files, headers=auth_headers), 400, "INVALID_FILE")


class _Lines(OCRProvider):
    def __init__(self, lines):
        self.lines = lines

    def extract_lines(self, image):
        return self.lines


class _Label(DrugLabelProvider):
    def lookup(self, query, max_results=3):
        names = {"프라네어캡슐": "프라네어캡슐(프란루카스트수화물)", "프리네어캡슐": "올프리캡슐"}
        name = names.get(query)
        return [DrugLabel(name, "가", "식약처 의약품 제품 허가정보", "https://x")] if name else []


class _Web(WebSearchProvider):
    def search(self, query, max_results=3):
        return []

    def suggest(self, query, limit=3):
        return [NameSuggestion(query, "프라네어캡슐")] if "프리네어" in query else []


def test_find_photo_drugs_uses_label_and_suggests_for_unknown():
    ocr = _Lines(["프라네어캡슐 1일 2회", "프리네어캡슐 1일 2회", "없는약정 1일 1회", "식후 30분"])
    drugs = find_photo_drugs(ocr, MockPublicDataClient(), _Label(), _Web(), b"x")
    assert [(d.text, d.confirmed, d.ask_name, d.suggestion) for d in drugs] == [
        ("프라네어캡슐", True, "프라네어캡슐", None),
        # 식약처가 다른 약(올프리캡슐)을 주면 같은 약으로 보지 않고 비슷한 이름을 제안한다
        ("프리네어캡슐", False, None, "프라네어캡슐"),
        ("없는약정", False, None, None),
    ]


def test_find_photo_drugs_no_text():
    assert find_photo_drugs(_Lines(["식후 30분"]), MockPublicDataClient(), _Label(), _Web(), b"x") == []
