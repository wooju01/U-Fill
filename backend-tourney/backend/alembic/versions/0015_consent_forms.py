"""동의서 전문 테이블 (문구는 코드가 아니라 DB에 버전별로 보관).

Revision ID: 0015_consent_forms
Revises: 0014_user_id_int
Create Date: 2026-12-15

- consent_forms를 새로 만든다. 동의서 항목·버전 유니크, 새 버전은 행을 추가한다.
  칸 순서는 모델(ConsentForm)과 같다: id → consent_key → version → title →
  intro(한 줄 요약) → text(전문) → caution_key/caution_text(빨간 강조) → created_at.
- 지금 쓰는 건강정보 동의서(2026-12-14) 한 행을 함께 넣는다.
"""

import sqlalchemy as sa
from alembic import op

revision = "0015_consent_forms"
down_revision = "0014_user_id_int"
branch_labels = None
depends_on = None

_SEED_INTRO = """이 동의는 일회성 승인이 아니라 U-Fill을 사용하는 동안 계속 유효하며, 철회하기 전까지 유지됩니다."""

_SEED_TEXT = """U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
U-Fill을 사용하는 동안 아래 목적으로 건강정보를 계속 수집·이용합니다: 복약 내역 등록·조회(심평원 진료정보 가져오기, 약 봉투 사진), 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공. 서비스 이용 중 새로 등록·가져오는 기록은 같은 목적을 위해 별도 동의 없이 계속 수집·이용됩니다.

2. 수집 항목
- 심평원 진료정보: 진료일자, 진료기관·진료과, 입원·외래 구분, 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액), 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수
- 약 봉투 사진: 사진에서 읽은 약 이름, 복용방법(1회 양·하루 횟수·일수·복용 시간), 조제일자

3. 민감정보 고지
위 항목 중 상병·처방·복약 정보는 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
위 정보는 U-Fill 서비스 이용이 이어지는 동안 보관됩니다(회원 탈퇴 시 지체 없이 파기). 심평원 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다. 약 봉투 사진 원본과 사진에서 읽은 글자 전체(환자 이름·병원·약국 정보 포함)는 저장하지 않으며, 서비스 이용에 필요한 복약 정보만 계속 저장·이용합니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 진료정보 가져오기와 약 봉투 사진 결과 자동 저장을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보를 삭제합니다. 동의 내용이 바뀌면 새 버전에 다시 동의해야 합니다.

시행일: 2026년 12월 14일 / U-Fill (수업 프로젝트)"""

_SEED_CAUTION_KEY = "동의 거부 및 철회"

_SEED_CAUTION_TEXT = """언제든 동의를 거부하거나 철회할 수 있습니다. 거부 시 진료정보 가져오기와 약 봉투 사진 결과 자동 저장을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보를 모두 삭제합니다."""


def upgrade() -> None:
    op.create_table(
        "consent_forms",
        sa.Column("id", sa.Integer(), primary_key=True),
        sa.Column("consent_key", sa.String(50), nullable=False, index=True),
        sa.Column("version", sa.String(20), nullable=False),
        sa.Column("title", sa.String(200), server_default="", nullable=False),
        sa.Column("intro", sa.Text(), server_default="", nullable=False),
        sa.Column("text", sa.Text(), server_default="", nullable=False),
        sa.Column("caution_key", sa.String(50), server_default="", nullable=False),
        sa.Column("caution_text", sa.Text(), server_default="", nullable=False),
        sa.Column("created_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
        sa.UniqueConstraint("consent_key", "version", name="uq_consent_forms_key_version"),
    )
    op.execute(
        sa.text(
            "INSERT INTO consent_forms "
            "(consent_key, version, title, intro, text, caution_key, caution_text) "
            "VALUES (:key, :version, :title, :intro, :text, :caution_key, :caution_text)"
        ).bindparams(
            key="health_info",
            version="2026-12-14",
            title="민감정보(건강정보) 수집·이용 동의서",
            intro=_SEED_INTRO,
            text=_SEED_TEXT,
            caution_key=_SEED_CAUTION_KEY,
            caution_text=_SEED_CAUTION_TEXT,
        )
    )


def downgrade() -> None:
    op.drop_table("consent_forms")
