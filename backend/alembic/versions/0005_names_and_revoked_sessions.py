"""medications 표시 이름 + 폐기 세션 테이블

Revision ID: 0005_names_and_revoked_sessions
Revises: 0004_medication_details
Create Date: 2026-12-09
"""

import sqlalchemy as sa
from alembic import op

revision = "0005_names_and_revoked_sessions"
down_revision = "0004_medication_details"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("medications", sa.Column("drug_name", sa.String(300), nullable=False, server_default=""))
    op.create_table(
        "revoked_sessions",
        sa.Column("sid", sa.String(64), primary_key=True),
        sa.Column("revoked_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
    )


def downgrade() -> None:
    op.drop_table("revoked_sessions")
    op.drop_column("medications", "drug_name")
