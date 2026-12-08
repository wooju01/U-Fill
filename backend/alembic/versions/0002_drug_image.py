"""drugs.image_url 추가

Revision ID: 0002_drug_image
Revises: 0001_initial
Create Date: 2026-12-08
"""

import sqlalchemy as sa
from alembic import op

revision = "0002_drug_image"
down_revision = "0001_initial"
branch_labels = None
depends_on = None


def upgrade() -> None:
    # e약은요 낱알 사진 주소
    op.add_column("drugs", sa.Column("image_url", sa.String(500)))


def downgrade() -> None:
    op.drop_column("drugs", "image_url")
