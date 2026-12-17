"""병용금기 저장 테이블 — 상세 화면에서 조회한 약의 DUR 병용금기만 저장

Revision ID: 0008_drug_combo_taboos
Revises: 0007_merge_drugs_users
Create Date: 2026-12-10
"""

import sqlalchemy as sa
from alembic import op

revision = "0008_drug_combo_taboos"
down_revision = "0007_merge_drugs_users"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        "drug_combo_taboos",
        sa.Column("id", sa.Integer(), primary_key=True),
        sa.Column("drug_id", sa.Integer(), sa.ForeignKey("drugs.id", ondelete="CASCADE"), nullable=False),
        sa.Column("ingredient", sa.String(300), nullable=False),
        sa.Column("ingredient_en", sa.String(300)),
        sa.Column("reason", sa.Text(), nullable=False),
        sa.Column("products", sa.ARRAY(sa.Text()), nullable=False, server_default="{}"),
    )
    op.create_index("ix_drug_combo_taboos_drug_id", "drug_combo_taboos", ["drug_id"])
    op.create_table(
        "drug_combo_taboo_fetches",
        sa.Column("drug_id", sa.Integer(), sa.ForeignKey("drugs.id", ondelete="CASCADE"), primary_key=True),
        sa.Column("total_rows", sa.Integer(), nullable=False),
        sa.Column("truncated", sa.Boolean(), nullable=False),
        sa.Column("fetched_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )


def downgrade() -> None:
    op.drop_table("drug_combo_taboo_fetches")
    op.drop_index("ix_drug_combo_taboos_drug_id", table_name="drug_combo_taboos")
    op.drop_table("drug_combo_taboos")
