"""pg_trgm 확장 + 제품명 trigram 인덱스 (오타가 있는 제품명 검색용)

Revision ID: 0003_pg_trgm
Revises: 0002_drug_image
Create Date: 2026-12-08
"""

from alembic import op

revision = "0003_pg_trgm"
down_revision = "0002_drug_image"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.execute("CREATE EXTENSION IF NOT EXISTS pg_trgm")
    op.execute("CREATE INDEX IF NOT EXISTS ix_drugs_product_name_trgm ON drugs USING gin (product_name gin_trgm_ops)")


def downgrade() -> None:
    op.execute("DROP INDEX IF EXISTS ix_drugs_product_name_trgm")
    op.execute("DROP EXTENSION IF EXISTS pg_trgm")
