"""심평원 내 진료정보 열람(PDF) 저장소: 진료 테이블 + 투약 처방/조제 구분 컬럼.

Revision ID: 0010_care_visits
Revises: 0009_merge_combo_chat
Create Date: 2026-12-10

- care_visits 테이블을 새로 만든다 (기본진료정보 1건 = 1행, 사용자별 row_hash 중복 방지).
- medications에 origin 컬럼을 더한다 (PDF 투약 행의 처방/조제 구분. 기존 행은 빈값).
"""

import sqlalchemy as sa
from alembic import op

revision = "0010_care_visits"
down_revision = "0009_merge_combo_chat"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.add_column("medications", sa.Column("origin", sa.String(20), server_default="", nullable=False))
    op.create_table(
        "care_visits",
        sa.Column("id", sa.Integer(), primary_key=True),
        sa.Column("profile_id", sa.String(50), nullable=False, index=True),
        sa.Column("visit_date", sa.String(20), server_default="", nullable=False),
        sa.Column("institution", sa.String(200), server_default="", nullable=False),
        sa.Column("department", sa.String(100), server_default="", nullable=False),
        sa.Column("visit_type", sa.String(20), server_default="", nullable=False),
        sa.Column("disease_code", sa.String(50), server_default="", nullable=False),
        sa.Column("disease_name", sa.String(300), server_default="", nullable=False),
        sa.Column("visit_days", sa.String(20), server_default="", nullable=False),
        sa.Column("total_cost", sa.String(50), server_default="", nullable=False),
        sa.Column("benefit_amount", sa.String(50), server_default="", nullable=False),
        sa.Column("self_cost", sa.String(50), server_default="", nullable=False),
        sa.Column("row_hash", sa.String(64), nullable=True),
        sa.Column("created_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
        sa.UniqueConstraint("profile_id", "row_hash", name="uq_care_visits_profile_hash"),
    )


def downgrade() -> None:
    op.drop_table("care_visits")
    op.drop_column("medications", "origin")
