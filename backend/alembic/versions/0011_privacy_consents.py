"""민감정보 수집·이용 동의 기록 테이블.

Revision ID: 0011_privacy_consents
Revises: 0010_care_visits
Create Date: 2026-12-10

- privacy_consents를 새로 만든다. 약관 버전별 1행 (사용자·항목·버전 유니크).
"""

import sqlalchemy as sa
from alembic import op

revision = "0011_privacy_consents"
down_revision = "0010_care_visits"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        "privacy_consents",
        sa.Column("id", sa.Integer(), primary_key=True),
        sa.Column("profile_id", sa.String(50), nullable=False, index=True),
        sa.Column("consent_key", sa.String(50), server_default="", nullable=False),
        sa.Column("version", sa.String(20), server_default="", nullable=False),
        sa.Column("agreed_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
        sa.Column("created_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
        sa.UniqueConstraint("profile_id", "consent_key", "version", name="uq_consents_profile_key_version"),
    )


def downgrade() -> None:
    op.drop_table("privacy_consents")
