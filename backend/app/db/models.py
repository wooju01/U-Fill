"""DB 테이블 정의 (SQLAlchemy 2.x). 종류 값은 VARCHAR + CHECK 제약으로 제한한다."""

import uuid
from datetime import datetime
from typing import Any

from sqlalchemy import (
    ARRAY,
    Boolean,
    CheckConstraint,
    DateTime,
    ForeignKey,
    Index,
    Integer,
    LargeBinary,
    String,
    Text,
    UniqueConstraint,
    Uuid,
    func,
)
from sqlalchemy.dialects.postgresql import JSONB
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
CHAT_ROLES = ("user", "assistant")
# pending: 서버가 답을 만드는 중 / done: 끝남 / error: 실패하거나 서버가 다시 켜져 중단됨
CHAT_STATUSES = ("pending", "done", "error")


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
    # 마약류 구분 (허가정보 NARCOTIC_KIND_CODE: '향정'·'마약' 등). ''이면 확인했는데 마약류 아님, NULL이면 아직 확인 못 함 (0017)
    narcotic_kind: Mapped[str | None] = mapped_column(String(20))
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


class DrugComboTaboo(Base):
    """병용금기: 이 약과 함께 먹으면 안 되는 상대 성분 하나 (DUR, 상세 화면에서 조회한 약만 저장)."""

    __tablename__ = "drug_combo_taboos"

    id: Mapped[int] = mapped_column(primary_key=True)
    drug_id: Mapped[int] = mapped_column(ForeignKey("drugs.id", ondelete="CASCADE"), index=True)
    ingredient: Mapped[str] = mapped_column(String(300))  # 상대 성분 (한글)
    ingredient_en: Mapped[str | None] = mapped_column(String(300))
    reason: Mapped[str] = mapped_column(Text)  # 금기 사유
    products: Mapped[list[str]] = mapped_column(ARRAY(Text), default=list, server_default="{}")  # 이 성분이 든 제품


class DrugComboTabooFetch(Base):
    """약마다 병용금기를 언제 조회했는지 (0건도 저장해 다시 부르지 않게)."""

    __tablename__ = "drug_combo_taboo_fetches"

    drug_id: Mapped[int] = mapped_column(ForeignKey("drugs.id", ondelete="CASCADE"), primary_key=True)
    total_rows: Mapped[int] = mapped_column(Integer)  # API 전체 건수 (상대 제품 기준)
    truncated: Mapped[bool] = mapped_column(Boolean)  # 건수가 많아 일부 페이지만 받았는지
    fetched_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class User(Base):
    """로그인 계정. 비밀번호는 해시만 저장한다."""

    __tablename__ = "users"
    __table_args__ = (CheckConstraint("id > 0", name="ck_users_id_positive"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    login_id: Mapped[str] = mapped_column(String(50), unique=True, index=True)
    password_hash: Mapped[str] = mapped_column(String(100))
    nickname: Mapped[str | None] = mapped_column(String(50))
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    # 승인제: pending(대기)/approved(승인)/rejected(거절). 가입하면 pending.
    status: Mapped[str] = mapped_column(Text, default="pending")
    # 관리자 플래그. 최초 관리자는 마이그레이션 뒤 수동 SQL로 지정한다.
    is_admin: Mapped[bool] = mapped_column(Boolean, default=False)


class Medication(Base):
    """사용자 복약 목록. 직접 등록 또는 심평원 가져오기(원본 11컬럼 + 행 해시)."""

    __tablename__ = "medications"
    __table_args__ = (
        UniqueConstraint("user_id", "row_hash", name="uq_medications_profile_hash"),
        CheckConstraint("user_id > 0", name="ck_medications_user_id_positive"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    user_id: Mapped[int] = mapped_column(Integer, index=True)  # users.id
    drug_id: Mapped[int | None] = mapped_column(ForeignKey("drugs.id", ondelete="RESTRICT"), default=None)
    # 표시용 이름 스냅샷 (카탈로그명이 바뀌어도 가져온 기록은 그대로 둔다)
    drug_name: Mapped[str] = mapped_column(String(300), default="")
    time_slots: Mapped[list[str]] = mapped_column(ARRAY(String(10)), default=list)
    memo: Mapped[str | None] = mapped_column(String(200))
    dispense_date: Mapped[str] = mapped_column(String(20), default="")
    prescriber: Mapped[str] = mapped_column(String(200), default="")
    dispenser: Mapped[str] = mapped_column(String(200), default="")
    product_name: Mapped[str] = mapped_column(String(300), default="")
    efficacy_class: Mapped[str] = mapped_column(String(200), default="")
    ingredient_text: Mapped[str] = mapped_column(String(500), default="")
    item_code: Mapped[str] = mapped_column(String(50), default="")
    unit: Mapped[str] = mapped_column(String(20), default="")
    dose_once: Mapped[str] = mapped_column(String(50), default="")
    doses_daily: Mapped[str] = mapped_column(String(20), default="")
    days_total: Mapped[str] = mapped_column(String(20), default="")
    # 심평원 PDF(내 진료정보 열람) 투약 행의 처방/조제 구분 (예: 외래·처방조제). 직접 등록·엑셀은 빈값
    origin: Mapped[str] = mapped_column(String(20), default="")
    # 직접 등록은 NULL (PostgreSQL UNIQUE는 NULL끼리 겹치지 않는다)
    row_hash: Mapped[str | None] = mapped_column(String(64), default=None)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class PrivacyConsent(Base):
    """민감정보(건강정보) 수집·이용 동의 기록. 약관 버전이 바뀌면 다시 받는다."""

    __tablename__ = "privacy_consents"
    __table_args__ = (
        UniqueConstraint("user_id", "consent_key", "version", name="uq_consents_profile_key_version"),
        CheckConstraint("user_id > 0", name="ck_privacy_consents_user_id_positive"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    user_id: Mapped[int] = mapped_column(Integer, index=True)  # users.id
    consent_key: Mapped[str] = mapped_column(String(50), default="")  # 예: hira_pdf_import
    version: Mapped[str] = mapped_column(String(20), default="")  # 동의서 시행일 (예: 2026-12-10)
    agreed_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class ConsentForm(Base):
    """민감정보 동의서 전문. 버전별로 행을 쌓고 새 버전은 행을 추가한다 (코드를 고치지 않음)."""

    __tablename__ = "consent_forms"
    __table_args__ = (
        UniqueConstraint("consent_key", "version", name="uq_consent_forms_key_version"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    consent_key: Mapped[str] = mapped_column(String(50), index=True)
    version: Mapped[str] = mapped_column(String(20))  # 동의서 시행일 (예: 2026-12-14)
    title: Mapped[str] = mapped_column(String(200), default="")
    intro: Mapped[str] = mapped_column(Text, default="")  # 전문 위에 크게 띄우는 한 줄 요약
    text: Mapped[str] = mapped_column(Text, default="")  # 전문 (접어서 보여주는 본문)
    caution_key: Mapped[str] = mapped_column(String(50), default="")  # 빨간 강조 주의점의 제목
    caution_text: Mapped[str] = mapped_column(Text, default="")  # 빨간 강조 주의점 내용
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class CareVisit(Base):
    """심평원 내 진료정보 열람(PDF 기본진료정보) 1건. 사용자별 row_hash로 중복을 막는다."""

    __tablename__ = "care_visits"
    __table_args__ = (
        UniqueConstraint("user_id", "row_hash", name="uq_care_visits_profile_hash"),
        CheckConstraint("user_id > 0", name="ck_care_visits_user_id_positive"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    user_id: Mapped[int] = mapped_column(Integer, index=True)  # users.id
    visit_date: Mapped[str] = mapped_column(String(20), default="")
    institution: Mapped[str] = mapped_column(String(200), default="")
    department: Mapped[str] = mapped_column(String(100), default="")
    visit_type: Mapped[str] = mapped_column(String(20), default="")  # 입원·외래
    disease_code: Mapped[str] = mapped_column(String(50), default="")  # 주상병코드
    disease_name: Mapped[str] = mapped_column(String(300), default="")  # 주상병명
    visit_days: Mapped[str] = mapped_column(String(20), default="")  # 내원일수
    total_cost: Mapped[str] = mapped_column(String(50), default="")  # 총 진료비
    benefit_amount: Mapped[str] = mapped_column(String(50), default="")  # 건강보험 등 혜택받은 금액
    self_cost: Mapped[str] = mapped_column(String(50), default="")  # 내가 낸 의료비
    row_hash: Mapped[str | None] = mapped_column(String(64), default=None)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class DateMemo(Base):
    """날짜별 메모 1건. 내 약 목록 날짜 카드 맨 위에 붙는다. 날짜당 하나."""

    __tablename__ = "date_memos"
    __table_args__ = (
        UniqueConstraint("user_id", "memo_date", name="uq_date_memos_profile_date"),
        CheckConstraint("user_id > 0", name="ck_date_memos_user_id_positive"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    user_id: Mapped[int] = mapped_column(Integer, index=True)  # users.id
    memo_date: Mapped[str] = mapped_column(String(8), default="")
    text: Mapped[str] = mapped_column(String(500), default="")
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


class RevokedSession(Base):
    """로그아웃으로 폐기된 세션 id. 같은 sid 토큰을 모두 막는다."""

    __tablename__ = "revoked_sessions"

    sid: Mapped[str] = mapped_column(String(64), primary_key=True)
    revoked_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class OcrJob(Base):
    """약 봉투 사진 분석 기록. 원본 사진은 저장하지 않는다."""

    __tablename__ = "ocr_jobs"
    __table_args__ = (CheckConstraint(_in("status", OCR_STATUSES), name="ck_ocr_jobs_status"),)

    id: Mapped[uuid.UUID] = mapped_column(Uuid, primary_key=True, default=uuid.uuid4)
    status: Mapped[str] = mapped_column(String(20))
    extracted_names: Mapped[list[str]] = mapped_column(ARRAY(Text), default=list)
    error: Mapped[str | None] = mapped_column(Text)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class ChatConversation(Base):
    """AI 채팅 대화방 (F07). 다른 기기에서 로그인해도 같은 대화를 본다."""

    __tablename__ = "chat_conversations"
    __table_args__ = (Index("ix_chat_conversations_user_updated", "user_id", "updated_at"),)

    id: Mapped[int] = mapped_column(primary_key=True)
    user_id: Mapped[int] = mapped_column(ForeignKey("users.id", ondelete="CASCADE"))
    # 목록에 보일 제목 (첫 질문 앞부분)
    title: Mapped[str] = mapped_column(String(100))
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    # 마지막 대화 시각 (목록은 최근 순)
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class ChatMessage(Base):
    """대화방의 말 하나. 답은 만드는 동안 pending으로 먼저 넣고, 끝나면 내용·근거를 채운다.

    사진 약 이름 확인 카드는 extra.photo_card에, 사진은 chat_photos에 따로 둔다.
    """

    __tablename__ = "chat_messages"
    __table_args__ = (
        CheckConstraint(_in("role", CHAT_ROLES), name="ck_chat_messages_role"),
        CheckConstraint(_in("status", CHAT_STATUSES), name="ck_chat_messages_status"),
        Index("ix_chat_messages_conversation", "conversation_id", "id"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    conversation_id: Mapped[int] = mapped_column(ForeignKey("chat_conversations.id", ondelete="CASCADE"))
    role: Mapped[str] = mapped_column(String(20))
    content: Mapped[str] = mapped_column(Text, default="")
    status: Mapped[str] = mapped_column(String(20), default="done")
    # 화면에 다시 그릴 것: 근거 카드·단계·이름 제안·응급 여부 (ChatResponse에서 reply를 뺀 나머지)
    extra: Mapped[dict | None] = mapped_column(JSONB, default=None)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class ChatPhoto(Base):
    """채팅에 올린 사진 (보기용으로 줄인 JPEG, 원본은 저장하지 않음). 사진을 보낸 사용자 말 하나에 한 장.

    대화방을 지우면 말과 함께 지워진다 (chat_messages → chat_photos 모두 ON DELETE CASCADE).
    사진에 이름·병원·약국이 찍혀 있을 수 있어 건강정보 동의(2026-12-16 버전)가 있을 때만 저장한다.
    """

    __tablename__ = "chat_photos"

    id: Mapped[int] = mapped_column(primary_key=True)
    message_id: Mapped[int] = mapped_column(ForeignKey("chat_messages.id", ondelete="CASCADE"), unique=True)
    mime: Mapped[str] = mapped_column(String(30), default="image/jpeg")
    data: Mapped[bytes] = mapped_column(LargeBinary)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


ANALYSIS_PHOTO_KINDS = ("envelope", "pill_front", "pill_back")


class AnalysisPhoto(Base):
    """알약·약봉투 검색 화면에서 분석한 사진 (보기용으로 줄인 JPEG, 원본은 저장하지 않음). 분석 한 번에 약 봉투 1장 / 알약 앞·뒷면.

    사진에 이름·병원·약국이 찍혀 있을 수 있어 건강정보 동의(2026-12-29 버전)가 있을 때만 저장한다.
    동의를 철회하거나 회원 탈퇴하면 지운다 (사용자 테이블과 외래 키는 걸지 않음 — 다른 사용자 테이블과 같음).
    """

    __tablename__ = "analysis_photos"
    __table_args__ = (
        CheckConstraint(_in("kind", ANALYSIS_PHOTO_KINDS), name="ck_analysis_photos_kind"),
        CheckConstraint("user_id > 0", name="ck_analysis_photos_user_id_positive"),
    )

    id: Mapped[int] = mapped_column(primary_key=True)
    user_id: Mapped[int] = mapped_column(Integer, index=True)  # users.id
    kind: Mapped[str] = mapped_column(String(20))  # envelope / pill_front / pill_back
    mime: Mapped[str] = mapped_column(String(30), default="image/jpeg")
    data: Mapped[bytes] = mapped_column(LargeBinary)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class PillIdentityRow(Base):
    """식약처 의약품 낱알식별 정보 한 건 (알약 사진으로 약 찾기). 품목일련번호(ITEM_SEQ)로 겹치지 않게 저장한다.

    *_key는 각인을 비교용으로 다듬은 글(대문자, 글자·숫자만)이라 pg_trgm 유사도로 찾는다.
    """

    __tablename__ = "pill_identities"

    item_seq: Mapped[str] = mapped_column(String(20), primary_key=True)
    item_name: Mapped[str] = mapped_column(String(300), default="")
    entp_name: Mapped[str] = mapped_column(String(200), default="")
    print_front: Mapped[str] = mapped_column(String(200), default="")
    print_back: Mapped[str] = mapped_column(String(200), default="")
    print_front_key: Mapped[str] = mapped_column(String(200), default="")
    print_back_key: Mapped[str] = mapped_column(String(200), default="")
    drug_shape: Mapped[str] = mapped_column(String(50), default="", index=True)
    color_front: Mapped[str] = mapped_column(String(50), default="", index=True)
    color_back: Mapped[str] = mapped_column(String(50), default="")
    line_front: Mapped[str] = mapped_column(String(50), default="")
    line_back: Mapped[str] = mapped_column(String(50), default="")
    form_name: Mapped[str] = mapped_column(String(100), default="")
    chart: Mapped[str] = mapped_column(Text, default="")
    image_url: Mapped[str] = mapped_column(String(500), default="")
    etc_otc: Mapped[str] = mapped_column(String(50), default="")
    class_name: Mapped[str] = mapped_column(String(200), default="")
    change_date: Mapped[str] = mapped_column(String(20), default="")
    fetched_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())


class PillIdentityRefresh(Base):
    """낱알식별 정보를 전체로 받은 기록 (다시 받을지 정할 때 마지막으로 끝난 시각을 본다)."""

    __tablename__ = "pill_identity_refreshes"

    id: Mapped[int] = mapped_column(primary_key=True)
    finished_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    total: Mapped[int] = mapped_column(Integer, default=0)


class DrugSafetyLookup(Base):
    """내 정보 '복용 주의'에 쓰는 식약처 조회 결과 (약을 등록할 때 그 약만). 사용자 정보는 없다."""

    __tablename__ = "drug_safety_lookups"

    kind: Mapped[str] = mapped_column(String(30), primary_key=True)
    lookup_key: Mapped[str] = mapped_column(String(500), primary_key=True)
    value: Mapped[Any] = mapped_column(JSONB)
    fetched_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
