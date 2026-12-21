"""내 정보 '복용 주의' 자료 저장: 식약처에서 받은 결과를 남겨 다시 부르지 않게 한다.

Revision ID: 0019_drug_safety_lookups
Revises: 0018_pill_identities
Create Date: 2026-12-21

- 약을 등록할 때 그 약의 자료만 받아 넣는다 (전체를 한꺼번에 받지 않음). 사용자 번호는 넣지 않는다.
- kind: 제품 정보·용량/기간 기준·병용금기·효능군, lookup_key: 보험코드·품목기준코드·제품명.
"""

import sqlalchemy as sa
from alembic import op
from sqlalchemy.dialects import postgresql

revision = "0019_drug_safety_lookups"
down_revision = "0018_pill_identities"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        "drug_safety_lookups",
        sa.Column("kind", sa.String(30), primary_key=True),
        sa.Column("lookup_key", sa.String(500), primary_key=True),
        sa.Column("value", postgresql.JSONB(), nullable=False),
        sa.Column("fetched_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )


def downgrade() -> None:
    op.drop_table("drug_safety_lookups")
