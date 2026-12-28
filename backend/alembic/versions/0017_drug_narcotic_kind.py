"""약 데이터에 마약류 구분 칸 추가 (drugs.narcotic_kind).

Revision ID: 0017_drug_narcotic_kind
Revises: 0016_chat_photos
Create Date: 2026-12-17

- 식약처 의약품 제품 허가정보의 NARCOTIC_KIND_CODE를 그대로 둔다 ('향정'·'마약' 등, 실측: 스틸녹스정 → 향정).
  e약은요·DUR에는 이 값이 없다.
- 빈 글('')은 허가정보로 확인했는데 마약류가 아님, NULL은 아직 확인하지 못함.
- 이미 있는 약은 `uv run python -m scripts.backfill_narcotic`로 채운다.
"""

import sqlalchemy as sa
from alembic import op

revision = "0017_drug_narcotic_kind"
down_revision = "0016_chat_photos"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("drugs", sa.Column("narcotic_kind", sa.String(20), nullable=True))


def downgrade() -> None:
    op.drop_column("drugs", "narcotic_kind")
