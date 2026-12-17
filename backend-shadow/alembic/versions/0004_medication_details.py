"""medications에 심평원 원본 11컬럼 + 행 해시를 추가한다.

Revision ID: 0004_medication_details
Revises: 0003_medications
Create Date: 2026-12-08
"""

from alembic import op
import sqlalchemy as sa

revision = "0004_medication_details"
down_revision = "0003_medications"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.alter_column("medications", "drug_id", existing_type=sa.Integer(), nullable=True)
    op.add_column("medications", sa.Column("dispense_date", sa.String(20), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("prescriber", sa.String(200), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("dispenser", sa.String(200), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("product_name", sa.String(300), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("efficacy_class", sa.String(200), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("ingredient_text", sa.String(500), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("item_code", sa.String(50), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("unit", sa.String(20), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("dose_once", sa.String(50), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("doses_daily", sa.String(20), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("days_total", sa.String(20), nullable=False, server_default=""))
    op.add_column("medications", sa.Column("row_hash", sa.String(64), nullable=True))
    op.create_unique_constraint("uq_medications_profile_hash", "medications", ["profile_id", "row_hash"])


def downgrade() -> None:
    op.drop_constraint("uq_medications_profile_hash", "medications", type_="unique")
    op.drop_column("medications", "row_hash")
    op.drop_column("medications", "days_total")
    op.drop_column("medications", "doses_daily")
    op.drop_column("medications", "dose_once")
    op.drop_column("medications", "unit")
    op.drop_column("medications", "item_code")
    op.drop_column("medications", "ingredient_text")
    op.drop_column("medications", "efficacy_class")
    op.drop_column("medications", "product_name")
    op.drop_column("medications", "dispenser")
    op.drop_column("medications", "prescriber")
    op.drop_column("medications", "dispense_date")
    op.alter_column("medications", "drug_id", existing_type=sa.Integer(), nullable=False)
