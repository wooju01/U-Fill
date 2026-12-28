"""drugs에 허가 상태(permit_status) 추가 — 동물용 약이 최신(2023) 허가 목록에 있는지

Revision ID: 0006_drug_permit_status
Revises: 0005_section_permit_info
Create Date: 2026-12-09
"""

import sqlalchemy as sa
from alembic import op

revision = "0006_drug_permit_status"
down_revision = "0005_section_permit_info"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("drugs", sa.Column("permit_status", sa.String(30)))
    # 이미 적재한 동물용 약은 모두 2023 허가 목록(CSV)에서 온 것
    op.execute("UPDATE drugs SET permit_status = '2023 허가 목록에 있음' WHERE kind = 'animal'")


def downgrade() -> None:
    op.drop_column("drugs", "permit_status")
