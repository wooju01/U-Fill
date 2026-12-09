"""drugs에 성분·약효 분류·전문/일반 구분 추가 (DUR 품목정보)

Revision ID: 0004_drug_dur_fields
Revises: 0003_pg_trgm
Create Date: 2026-12-08
"""

import sqlalchemy as sa
from alembic import op
from sqlalchemy.dialects import postgresql

revision = "0004_drug_dur_fields"
down_revision = "0003_pg_trgm"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("drugs", sa.Column("ingredients", postgresql.ARRAY(sa.Text), nullable=False, server_default="{}"))
    op.add_column("drugs", sa.Column("efficacy_group", sa.String(200)))
    op.add_column("drugs", sa.Column("etc_otc", sa.String(20)))


def downgrade() -> None:
    for column in ("etc_otc", "efficacy_group", "ingredients"):
        op.drop_column("drugs", column)
