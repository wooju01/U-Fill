"""초기 테이블 + pgvector 확장

Revision ID: 0001_initial
Revises:
Create Date: 2026-12-08
"""

import sqlalchemy as sa
from alembic import op
from pgvector.sqlalchemy import Vector
from sqlalchemy.dialects import postgresql

from app.core.config import get_settings

revision = "0001_initial"
down_revision = None
branch_labels = None
depends_on = None


def upgrade() -> None:
    # pgvector 확장 (임베딩 벡터를 같은 DB에 저장)
    op.execute("CREATE EXTENSION IF NOT EXISTS vector")
    dim = get_settings().embedding_dim

    op.create_table(
        "drugs",
        sa.Column("id", sa.Integer, primary_key=True),
        sa.Column("kind", sa.String(20), nullable=False),
        sa.Column("product_name", sa.String(300), nullable=False),
        sa.Column("company_name", sa.String(200)),
        sa.Column("item_code", sa.String(50), unique=True),
        sa.Column("source", sa.String(100), nullable=False),
        sa.Column("updated_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
        sa.CheckConstraint("kind IN ('human', 'animal', 'supplement', 'plant')", name="ck_drugs_kind"),
    )
    op.create_index("ix_drugs_kind", "drugs", ["kind"])
    op.create_index("ix_drugs_product_name", "drugs", ["product_name"])

    op.create_table(
        "drug_sections",
        sa.Column("id", sa.Integer, primary_key=True),
        sa.Column("drug_id", sa.Integer, sa.ForeignKey("drugs.id", ondelete="CASCADE"), nullable=False),
        sa.Column("section_type", sa.String(20), nullable=False),
        sa.Column("body", sa.Text, nullable=False),
        sa.Column("source", sa.String(100), nullable=False),
        sa.CheckConstraint(
            "section_type IN ('효능', '사용법', '주의사항', '상호작용', '부작용', '보관법')",
            name="ck_drug_sections_type",
        ),
    )
    op.create_index("ix_drug_sections_drug_id", "drug_sections", ["drug_id"])

    op.create_table(
        "drug_chunks",
        sa.Column("id", sa.Integer, primary_key=True),
        sa.Column("section_id", sa.Integer, sa.ForeignKey("drug_sections.id", ondelete="CASCADE"), nullable=False),
        sa.Column("body", sa.Text, nullable=False),
        sa.Column("embedding", Vector(dim)),
    )
    op.create_index("ix_drug_chunks_section_id", "drug_chunks", ["section_id"])

    op.create_table(
        "my_meds",
        sa.Column("id", sa.Integer, primary_key=True),
        sa.Column("profile_id", sa.String(50), nullable=False),
        sa.Column("drug_id", sa.Integer, sa.ForeignKey("drugs.id", ondelete="RESTRICT"), nullable=False),
        sa.Column("time_slots", postgresql.ARRAY(sa.String(10)), nullable=False),
        sa.Column("memo", sa.String(200)),
        sa.Column("created_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
    )
    op.create_index("ix_my_meds_profile_id", "my_meds", ["profile_id"])

    op.create_table(
        "interaction_rules",
        sa.Column("id", sa.Integer, primary_key=True),
        sa.Column("rule_type", sa.String(20), nullable=False),
        sa.Column("ingredient_a", sa.String(200), nullable=False),
        sa.Column("ingredient_b", sa.String(200), nullable=False),
        sa.Column("description", sa.Text, nullable=False),
        sa.Column("source", sa.String(100), nullable=False),
        sa.CheckConstraint("rule_type IN ('병용금기', '효능군중복')", name="ck_interaction_rules_type"),
    )
    op.create_index("ix_interaction_rules_ingredient_a", "interaction_rules", ["ingredient_a"])
    op.create_index("ix_interaction_rules_ingredient_b", "interaction_rules", ["ingredient_b"])

    op.create_table(
        "ocr_jobs",
        sa.Column("id", sa.Uuid, primary_key=True),
        sa.Column("status", sa.String(20), nullable=False),
        sa.Column("extracted_names", postgresql.ARRAY(sa.Text), nullable=False, server_default="{}"),
        sa.Column("error", sa.Text),
        sa.Column("created_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
        sa.CheckConstraint("status IN ('pending', 'done', 'failed')", name="ck_ocr_jobs_status"),
    )


def downgrade() -> None:
    for table in ("ocr_jobs", "interaction_rules", "my_meds", "drug_chunks", "drug_sections", "drugs"):
        op.drop_table(table)
    op.execute("DROP EXTENSION IF EXISTS vector")
