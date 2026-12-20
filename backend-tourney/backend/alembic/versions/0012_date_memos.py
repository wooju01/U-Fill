"""일자별 메모 저장소.

Revision ID: 0012_date_memos
Revises: 0011_privacy_consents
Create Date: 2026-12-11

- date_memos 테이블을 새로 만든다 (날짜당 1건, 사용자별 날짜 중복 방지).
"""

import sqlalchemy as sa
from alembic import op

revision = "0012_date_memos"
down_revision = "0011_privacy_consents"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        "date_memos",
        sa.Column("id", sa.Integer(), primary_key=True),
        sa.Column("profile_id", sa.String(50), nullable=False, index=True),
        sa.Column("memo_date", sa.String(8), server_default="", nullable=False),
        sa.Column("text", sa.String(500), server_default="", nullable=False),
        sa.Column("created_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
        sa.UniqueConstraint("profile_id", "memo_date", name="uq_date_memos_profile_date"),
    )


def downgrade() -> None:
    op.drop_table("date_memos")
