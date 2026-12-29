"""알약·약봉투 검색 사진 테이블 + 건강정보 동의서 새 버전(2026-12-29).

Revision ID: 0021_analysis_photos
Revises: 0020_users_approval
Create Date: 2026-12-29

- analysis_photos를 새로 만든다. 알약·약봉투 검색 화면에서 분석한 사진을 보기용으로 줄인 JPEG로 둔다
  (원본은 저장하지 않음). 종류는 약 봉투(envelope)·알약 앞면(pill_front)·뒷면(pill_back).
  채팅 사진(chat_photos)은 채팅 메시지에 붙는 구조라 따로 둔다.
- 2026-12-16 버전은 '약 봉투 화면에 올린 사진 원본은 저장하지 않음'이라 이 저장을 덮지 못해 동의서를 새 버전으로 올린다.
  이미 동의한 사람은 다음에 사진을 분석할 때 새 버전에 다시 동의한다.
"""

import sqlalchemy as sa
from alembic import op

revision = "0021_analysis_photos"
down_revision = "0020_users_approval"
branch_labels = None
depends_on = None

_VERSION = "2026-12-29"

_INTRO = """이 동의는 일회성 승인이 아니라 U-Fill을 사용하는 동안 계속 유효하며, 철회하기 전까지 유지됩니다."""

_TEXT = """U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
U-Fill을 사용하는 동안 아래 목적으로 건강정보를 계속 수집·이용합니다: 복약 내역 등록·조회(심평원 진료정보 가져오기, 약 봉투 사진), 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공, AI 채팅에서 어떤 사진으로 질문했는지 다시 보기, 약 봉투·알약 사진 분석 기록 보관. 서비스 이용 중 새로 등록·가져오는 기록은 같은 목적을 위해 별도 동의 없이 계속 수집·이용됩니다.

2. 수집 항목
- 심평원 진료정보: 진료일자, 진료기관·진료과, 입원·외래 구분, 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액), 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수
- 약 봉투 사진: 사진에서 읽은 약 이름, 복용방법(1회 양·하루 횟수·일수·복용 시간), 조제일자
- 약 봉투·알약 사진 화면에서 분석한 사진: 보기용으로 줄인 사진(약 봉투 사진에는 환자 이름·병원·약국 정보가 함께 담길 수 있음)
- AI 채팅에 올린 사진: 보기용으로 줄인 사진(사진에 적힌 환자 이름·병원·약국 정보가 함께 담길 수 있음), 대화 기록과 함께 저장

3. 민감정보 고지
위 항목 중 상병·처방·복약 정보와 분석·채팅에 올린 사진은 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
위 정보는 U-Fill 서비스 이용이 이어지는 동안 보관됩니다(회원 탈퇴 시 지체 없이 파기). 심평원 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다. 약 봉투·알약 사진 화면과 AI 채팅에 올린 사진은 원본이 아니라 보기용으로 줄인 사진만 저장하고, 사진에서 읽은 글자 전체(환자 이름·병원·약국 정보 포함)는 저장하지 않습니다. 저장한 사진은 동의를 철회하거나 회원 탈퇴하면 함께 삭제하며, 채팅에 올린 사진은 그 대화를 지울 때도 삭제합니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 진료정보 가져오기, 약 봉투·알약 사진 분석, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 분석·채팅에 올린 사진을 삭제합니다. 동의 내용이 바뀌면 새 버전에 다시 동의해야 합니다.

시행일: 2026년 12월 29일 / U-Fill (수업 프로젝트)"""

_CAUTION_KEY = "동의 거부 및 철회"

_CAUTION_TEXT = """언제든 동의를 거부하거나 철회할 수 있습니다. 거부 시 진료정보 가져오기, 약 봉투·알약 사진 분석, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 분석·채팅에 올린 사진을 모두 삭제합니다."""


def upgrade() -> None:
    op.create_table(
        "analysis_photos",
        sa.Column("id", sa.Integer(), primary_key=True),
        sa.Column("user_id", sa.Integer(), nullable=False),
        sa.Column("kind", sa.String(20), nullable=False),
        sa.Column("mime", sa.String(30), server_default="image/jpeg", nullable=False),
        sa.Column("data", sa.LargeBinary(), nullable=False),
        sa.Column("created_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
        sa.CheckConstraint("kind IN ('envelope', 'pill_front', 'pill_back')", name="ck_analysis_photos_kind"),
        sa.CheckConstraint("user_id > 0", name="ck_analysis_photos_user_id_positive"),
    )
    op.create_index("ix_analysis_photos_user_id", "analysis_photos", ["user_id"])
    op.execute(
        sa.text(
            "INSERT INTO consent_forms "
            "(consent_key, version, title, intro, text, caution_key, caution_text) "
            "VALUES (:key, :version, :title, :intro, :text, :caution_key, :caution_text)"
        ).bindparams(
            key="health_info",
            version=_VERSION,
            title="민감정보(건강정보) 수집·이용 동의서",
            intro=_INTRO,
            text=_TEXT,
            caution_key=_CAUTION_KEY,
            caution_text=_CAUTION_TEXT,
        )
    )


def downgrade() -> None:
    op.execute(
        sa.text("DELETE FROM consent_forms WHERE consent_key = 'health_info' AND version = :v").bindparams(v=_VERSION)
    )
    op.drop_index("ix_analysis_photos_user_id", table_name="analysis_photos")
    op.drop_table("analysis_photos")
