"""DB 테이블 정의 (SQLAlchemy 2.x). 종류 값은 VARCHAR + CHECK 제약으로 제한한다."""

import uuid
from datetime import datetime

from sqlalchemy import ARRAY, CheckConstraint, DateTime, ForeignKey, String, Text, Uuid, func
from sqlalchemy.orm import DeclarativeBase, Mapped, mapped_column

from app.db.vector import embedding_type


class Base(DeclarativeBase):
    pass


def _in(column: str, values: tuple[str, ...]) -> str:
    return f"{column} IN ({', '.join(repr(v) for v in values)})"


DRUG_KINDS = ("human", "animal", "supplement", "plant")
SECTION_TYPES = ("효능", "사용법", "주의사항", "상호작용", "부작용", "보관법", "허가정보")
RULE_TYPES = ("병용금기", "효능군중복")
OCR_STATUSES = ("pending", "done", "failed")


class Drug(Base):
    """약 기본 정보."""

    __tablename__ = "drugs"
    __table_args__ = (CheckConstraint(_in("kind", DRUG_KINDS), name="ck_drugs_kind"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    kind: Mapped[str] = mapped_column(String(20), index=True)
    product_name: Mapped[str] = mapped_column(String(300), index=True)
    company_name: Mapped[str | None] = mapped_column(String(200))
    item_code: Mapped[str | None] = mapped_column(String(50), unique=True)  # 품목기준코드
    image_url: Mapped[str | None] = mapped_column(String(500))  # 낱알 사진 주소 (e약은요 itemImage)
    ingredients: Mapped[list[str]] = mapped_column(ARRAY(Text), default=list, server_default="{}")  # DUR 성분
    efficacy_group: Mapped[str | None] = mapped_column(String(200))  # 약효 분류 (DUR CLASS_NO)
    etc_otc: Mapped[str | None] = mapped_column(String(20))  # 전문의약품 / 일반의약품
    # 동물용 약: '2023 허가 목록에 있음' / '2023 허가 목록에 없음'(허가 취소 가능성. 실제 취소 여부는 확인 못 함)
    permit_status: Mapped[str | None] = mapped_column(String(30))
    source: Mapped[str] = mapped_column(String(100))
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class DrugSection(Base):
    """약 정보 항목 (효능/사용법/주의사항/상호작용/부작용/보관법/허가정보)."""

    __tablename__ = "drug_sections"
    __table_args__ = (CheckConstraint(_in("section_type", SECTION_TYPES), name="ck_drug_sections_type"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    drug_id: Mapped[int] = mapped_column(ForeignKey("drugs.id", ondelete="CASCADE"), index=True)
    section_type: Mapped[str] = mapped_column(String(20))
    body: Mapped[str] = mapped_column(Text)
    source: Mapped[str] = mapped_column(String(100))


class DrugChunk(Base):
    """검색용 청크 + 임베딩 벡터."""

    __tablename__ = "drug_chunks"

    id: Mapped[int] = mapped_column(primary_key=True)
    section_id: Mapped[int] = mapped_column(ForeignKey("drug_sections.id", ondelete="CASCADE"), index=True)
    body: Mapped[str] = mapped_column(Text)
    embedding = mapped_column(embedding_type())


class MyMed(Base):
    """사용자 복약 목록. 시연용 가짜 프로필만 사용한다."""

    __tablename__ = "my_meds"

    id: Mapped[int] = mapped_column(primary_key=True)
    profile_id: Mapped[str] = mapped_column(String(50), index=True)
    drug_id: Mapped[int] = mapped_column(ForeignKey("drugs.id", ondelete="RESTRICT"))
    time_slots: Mapped[list[str]] = mapped_column(ARRAY(String(10)))
    memo: Mapped[str | None] = mapped_column(String(200))
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class InteractionRule(Base):
    """DUR 규칙 (병용금기 / 효능군중복). 효능군중복은 ingredient_a에 효능군 이름을 넣는다."""

    __tablename__ = "interaction_rules"
    __table_args__ = (CheckConstraint(_in("rule_type", RULE_TYPES), name="ck_interaction_rules_type"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    rule_type: Mapped[str] = mapped_column(String(20))
    ingredient_a: Mapped[str] = mapped_column(String(200), index=True)
    ingredient_b: Mapped[str] = mapped_column(String(200), index=True)
    description: Mapped[str] = mapped_column(Text)
    source: Mapped[str] = mapped_column(String(100))


class OcrJob(Base):
    """약 봉투 사진 분석 기록. 원본 사진은 저장하지 않는다."""

    __tablename__ = "ocr_jobs"
    __table_args__ = (CheckConstraint(_in("status", OCR_STATUSES), name="ck_ocr_jobs_status"),)

    id: Mapped[uuid.UUID] = mapped_column(Uuid, primary_key=True, default=uuid.uuid4)
    status: Mapped[str] = mapped_column(String(20))
    extracted_names: Mapped[list[str]] = mapped_column(ARRAY(Text), default=list)
    error: Mapped[str | None] = mapped_column(Text)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
