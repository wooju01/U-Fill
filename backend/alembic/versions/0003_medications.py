"""my_meds 테이블 개명

Revision ID: 0003_medications
Revises: 0002_users
Create Date: 2026-12-08
"""

from alembic import op

revision = "0003_medications"
down_revision = "0002_users"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.rename_table("my_meds", "medications")
    op.execute("ALTER INDEX ix_my_meds_profile_id RENAME TO ix_medications_profile_id")


def downgrade() -> None:
    op.execute("ALTER INDEX ix_medications_profile_id RENAME TO ix_my_meds_profile_id")
    op.rename_table("medications", "my_meds")
