"""e약은요 적재 경로: 응답 파싱 → 청킹 → 임베딩 입력 (DB·네트워크 없이)."""

from datetime import date

from app.providers.embedding.mock import MockEmbedding
from app.providers.public_data.e_drug import clean_text, parse_item
from app.rag.chunker import chunk_text
from app.rag.indexer import build_chunk_vectors, embedding_input

SAMPLE = {
    "entpName": "예시제약(주)",
    "itemName": "소화정 (예시)",
    "itemSeq": "200000001",
    "efcyQesitm": "<p>이 약은 소화불량, 체함에 사용합니다.</p>\n",
    "useMethodQesitm": "1회 1정, 1일 3회 식후에 복용합니다.\n",
    "atpnWarnQesitm": "경고 문장입니다.",
    "atpnQesitm": "주의 문장입니다.\n\n임부는 상의하십시오.\n",
    "intrcQesitm": None,
    "seQesitm": None,
    "depositMethodQesitm": "실온에서 보관하십시오.&nbsp;",
    "updateDe": "2024-05-09",
    "itemImage": None,
}


def test_parse_item_maps_sections():
    drug = parse_item(SAMPLE)
    assert drug.item_code == "200000001" and drug.updated_at == date(2024, 5, 9)
    types = [s.section_type for s in drug.sections]
    assert types == ["효능", "사용법", "주의사항", "보관법"]  # 빈 항목은 빠지고, 경고+주의는 하나로
    assert "<p>" not in drug.sections[0].body
    assert drug.sections[2].body.startswith("경고 문장입니다.\n주의 문장입니다.")


def test_clean_text():
    assert clean_text("a&amp;b <b>굵게</b>\n\n  다음 줄 ") == "a&b 굵게\n다음 줄"
    assert clean_text(None) == ""


def test_chunk_text_keeps_sentences_and_limit():
    text = " ".join(f"{i}번째 문장입니다." for i in range(60))
    chunks = chunk_text(text, max_chars=100, overlap=20)
    assert len(chunks) > 1 and all(len(c) <= 100 for c in chunks)
    assert all(c.endswith("다.") for c in chunks)  # 문장 중간에서 자르지 않음
    assert chunk_text("   ") == []


def test_chunk_text_splits_very_long_sentence():
    chunks = chunk_text("가" * 1200, max_chars=500, overlap=50)
    assert [len(c) for c in chunks] == [500, 500, 300]


def test_build_chunk_vectors_uses_product_name():
    drug = parse_item(SAMPLE)
    seen: list[str] = []

    class Spy(MockEmbedding):
        def embed(self, texts):
            seen.extend(texts)
            return super().embed(texts)

    chunks = build_chunk_vectors(drug.product_name, drug.sections, Spy(8))
    assert len(chunks) == len(seen) >= 4
    assert seen[0] == embedding_input("소화정 (예시)", "효능", chunks[0].body)
    assert chunks[2].section_type == "주의사항" and len(chunks[0].embedding) == 8


def test_fetch_and_save_by_name_saves_only_new():
    from app.services import drug_loader

    class FakeApi:
        def search_by_name(self, item_name, limit=30):
            return [parse_item(SAMPLE)]

    class FakeRepo:
        def __init__(self, existing):
            self.existing, self.saved, self.commits = existing, [], 0

        def has_drug(self, item_code):
            return any(code == item_code for code, _ in self.existing)

        def has_source(self, item_code, source):
            return (item_code, source) in self.existing

        def sections_to_store(self, fetched, source):
            return fetched

        def save_drug(self, kind, fetched, source, chunks):
            self.saved.append((fetched.item_code, source, len(chunks)))
            return 1

        def commit(self):
            self.commits += 1

    repo = FakeRepo(existing=set())
    a, b = drug_loader.NameApi(FakeApi(), "A", "human"), drug_loader.NameApi(FakeApi(), "B", "human")
    new = drug_loader.fetch_and_save_by_name([a, b], repo, "소화정")
    assert [(d.item_code, na.source) for d, na in new] == [("200000001", "A"), ("200000001", "B")]
    assert all(n == 0 for *_, n in repo.saved)  # 처음에는 청크 없이 저장
    drug_loader.embed_and_save(new[:1], MockEmbedding(8), repo)
    assert repo.saved[-1][2] > 0  # 백그라운드 저장에는 청크가 있음

    repo = FakeRepo(existing={("200000001", "A")})
    new = drug_loader.fetch_and_save_by_name([a], repo, "소화정")
    assert new == [] and repo.commits == 0

    # new_drug_status: DB에 없던 약에만 허가 상태를 적는다 (예전 자료 API)
    old = drug_loader.NameApi(FakeApi(), "C", "animal", new_drug_status="목록에 없음")
    new = drug_loader.fetch_and_save_by_name([old], FakeRepo(existing=set()), "소화정")
    assert new[0][0].permit_status == "목록에 없음"
    new = drug_loader.fetch_and_save_by_name([old], FakeRepo(existing={("200000001", "X")}), "소화정")
    assert new[0][0].permit_status is None


def test_looks_like_product_name():
    from app.services.drug_loader import looks_like_product_name

    assert looks_like_product_name("타이레놀")
    assert not looks_like_product_name("기침이 나고 가래가 있을 때")
    assert not looks_like_product_name("약")
