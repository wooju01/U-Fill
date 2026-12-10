"""AI 채팅이 식약처에서 찾은 설명서를 우리 약 데이터에 저장하는 규칙 (services/drug_loader.save_labels)."""

from datetime import date

from app.providers.drug_label.base import DrugLabel, LabelSection
from app.providers.drug_label.mfds import E_DRUG_SOURCE, PERMIT_SOURCE, parse_e_drug, parse_permit
from app.services import drug_loader


class FakeWriter:
    """저장소 대신: 어떤 약에 어떤 출처가 저장됐는지만 기억한다."""

    def __init__(self, existing: dict[str, set[str]] | None = None) -> None:
        self.sources = {code: set(s) for code, s in (existing or {}).items()}
        self.saved: list[tuple[str, object, str, list]] = []
        self.commits = 0

    def has_drug(self, item_code: str) -> bool:
        return item_code in self.sources

    def drug_id(self, item_code: str) -> int | None:
        return 1 if item_code in self.sources else None

    def has_source(self, item_code: str, source: str) -> bool:
        return source in self.sources.get(item_code, set())

    def sections_to_store(self, fetched, source):
        return fetched

    def save_drug(self, kind, fetched, source, chunks) -> int:
        self.sources.setdefault(fetched.item_code, set()).add(source)
        self.saved.append((kind, fetched, source, chunks))
        return 1

    def commit(self) -> None:
        self.commits += 1


class FakeEmbedder:
    def embed(self, texts: list[str]) -> list[list[float]]:
        return [[0.0] for _ in texts]


def _label(code: str, source: str = E_DRUG_SOURCE, sections=None) -> DrugLabel:
    if sections is None:
        sections = [LabelSection("효능", "두통에 써요.")]
    return DrugLabel("가나정(예시)", "가나제약(예시)", source, "", sections, item_code=code)


def test_saves_full_text_and_merges_same_section():
    long_body = "가" * 2000  # 채팅이 AI에게 넘길 때 자르는 길이(600자)보다 길어도 그대로 저장한다
    label = _label("1", sections=[
        LabelSection("주의사항", "경고 문장."),
        LabelSection("주의사항", long_body),
        LabelSection("부작용", "발진."),
    ])
    writer = FakeWriter()

    saved = drug_loader.save_labels([label], writer)

    assert len(saved) == 1
    kind, fetched, source, chunks = writer.saved[0]
    assert (kind, source, chunks) == ("human", E_DRUG_SOURCE, [])
    bodies = {s.section_type: s.body for s in fetched.sections}
    assert bodies["주의사항"] == "경고 문장.\n" + long_body
    assert bodies["부작용"] == "발진."
    assert all(s.source == E_DRUG_SOURCE for s in fetched.sections)
    assert writer.commits == 1


def test_skips_without_item_code_or_sections():
    writer = FakeWriter()
    assert drug_loader.save_labels([_label(""), _label("2", sections=[])], writer) == []
    assert writer.saved == []


def test_skips_encyclopedia_or_unknown_source():
    writer = FakeWriter()
    assert drug_loader.save_labels([_label("3", source="네이버 지식백과")], writer) == []


def test_does_not_save_same_source_twice():
    writer = FakeWriter({"4": {E_DRUG_SOURCE}})
    assert drug_loader.save_labels([_label("4")], writer) == []
    # 한 번의 채팅에서 같은 약을 두 번 찾아도 한 번만 넣는다
    writer = FakeWriter()
    assert len(drug_loader.save_labels([_label("5"), _label("5")], writer)) == 1


def test_permit_does_not_cover_e_drug():
    writer = FakeWriter({"6": {E_DRUG_SOURCE}})
    assert drug_loader.save_labels([_label("6", source=PERMIT_SOURCE)], writer) == []


def test_permit_saved_for_dur_only_drug():
    writer = FakeWriter({"7": {"식약처 DUR"}})
    saved = drug_loader.save_labels([_label("7", source=PERMIT_SOURCE)], writer)
    assert [source for _, source in saved] == [PERMIT_SOURCE]


def test_embed_labels_saves_chunks():
    writer = FakeWriter()
    saved = drug_loader.save_labels([_label("8")], writer)
    drug_loader.embed_labels(saved, FakeEmbedder(), writer)
    _, _, source, chunks = writer.saved[-1]
    assert source == E_DRUG_SOURCE
    assert chunks and chunks[0].body == "두통에 써요."


def test_parsers_keep_item_code():
    e_drug = parse_e_drug({"body": {"items": [{
        "itemName": "가나정(예시)", "entpName": "가나제약(예시)", "itemSeq": 123,
        "efcyQesitm": "두통", "itemImage": "https://example.com/a.png", "updateDe": "2024-05-01",
    }]}})[0]
    assert (e_drug.item_code, e_drug.image_url, e_drug.updated_at) == ("123", "https://example.com/a.png", date(2024, 5, 1))

    permit = parse_permit({"body": {"items": [{
        "ITEM_NAME": "다라정(예시)", "ENTP_NAME": "다라제약(예시)", "ITEM_SEQ": "456",
        "ETC_OTC_CODE": "전문의약품", "EE_DOC_DATA": "<DOC><ARTICLE title=\"혈전 예방\"/></DOC>",
    }]}})[0]
    assert (permit.item_code, permit.etc_otc, permit.prescription) == ("456", "전문의약품", True)
