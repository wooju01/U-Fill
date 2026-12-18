"""알약 사진으로 약 찾기: 식약처 의약품 낱알식별 정보 테이블.

Revision ID: 0018_pill_identities
Revises: 0017_drug_narcotic_kind
Create Date: 2026-12-18

- pill_identities: 품목일련번호(ITEM_SEQ)가 기본 키라 같은 약은 한 줄(다시 받으면 덮어씀).
  각인은 비교용으로 다듬은 칸(*_key)에 pg_trgm 색인을 건다 (비슷한 글자도 찾게).
- pill_identity_refreshes: 전체를 받은 기록 (마지막으로 받은 지 7일이 지났는지 본다).
- 데이터는 `uv run python -m scripts.ingest_pill_id`로 받는다 (약 2만 5천 건, 1~2분).
"""

import sqlalchemy as sa
from alembic import op

revision = "0018_pill_identities"
down_revision = "0017_drug_narcotic_kind"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.execute("CREATE EXTENSION IF NOT EXISTS pg_trgm")
    op.create_table(
        "pill_identities",
        sa.Column("item_seq", sa.String(20), primary_key=True),
        sa.Column("item_name", sa.String(300), nullable=False, server_default=""),
        sa.Column("entp_name", sa.String(200), nullable=False, server_default=""),
        sa.Column("print_front", sa.String(200), nullable=False, server_default=""),
        sa.Column("print_back", sa.String(200), nullable=False, server_default=""),
        sa.Column("print_front_key", sa.String(200), nullable=False, server_default=""),
        sa.Column("print_back_key", sa.String(200), nullable=False, server_default=""),
        sa.Column("drug_shape", sa.String(50), nullable=False, server_default=""),
        sa.Column("color_front", sa.String(50), nullable=False, server_default=""),
        sa.Column("color_back", sa.String(50), nullable=False, server_default=""),
        sa.Column("line_front", sa.String(50), nullable=False, server_default=""),
        sa.Column("line_back", sa.String(50), nullable=False, server_default=""),
        sa.Column("form_name", sa.String(100), nullable=False, server_default=""),
        sa.Column("chart", sa.Text(), nullable=False, server_default=""),
        sa.Column("image_url", sa.String(500), nullable=False, server_default=""),
        sa.Column("etc_otc", sa.String(50), nullable=False, server_default=""),
        sa.Column("class_name", sa.String(200), nullable=False, server_default=""),
        sa.Column("change_date", sa.String(20), nullable=False, server_default=""),
        sa.Column("fetched_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
    )
    op.create_index("ix_pill_identities_drug_shape", "pill_identities", ["drug_shape"])
    op.create_index("ix_pill_identities_color_front", "pill_identities", ["color_front"])
    op.execute("CREATE INDEX ix_pill_identities_front_trgm ON pill_identities USING gin (print_front_key gin_trgm_ops)")
    op.execute("CREATE INDEX ix_pill_identities_back_trgm ON pill_identities USING gin (print_back_key gin_trgm_ops)")
    op.create_table(
        "pill_identity_refreshes",
        sa.Column("id", sa.Integer(), primary_key=True),
        sa.Column("finished_at", sa.DateTime(timezone=True), nullable=False, server_default=sa.func.now()),
        sa.Column("total", sa.Integer(), nullable=False, server_default="0"),
    )


def downgrade() -> None:
    op.drop_table("pill_identity_refreshes")
    op.execute("DROP INDEX IF EXISTS ix_pill_identities_back_trgm")
    op.execute("DROP INDEX IF EXISTS ix_pill_identities_front_trgm")
    op.drop_table("pill_identities")
