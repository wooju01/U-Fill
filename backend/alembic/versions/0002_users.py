"""로그인 계정 테이블

Revision ID: 0002_users
Revises: 0001_initial
Create Date: 2026-12-08
"""

import sqlalchemy as sa
from alembic import op

revision = "0002_users"
down_revision = "0001_initial"
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        "users",
        sa.Column("id", sa.Integer, primary_key=True),
        sa.Column("login_id", sa.String(50), nullable=False, unique=True),
        sa.Column("password_hash", sa.String(100), nullable=False),
        sa.Column("nickname", sa.String(50)),
        sa.Column("created_at", sa.DateTime(timezone=True), server_default=sa.func.now(), nullable=False),
    )
    op.create_index("ix_users_login_id", "users", ["login_id"])


def downgrade() -> None:
    op.drop_index("ix_users_login_id", table_name="users")
    op.drop_table("users")
