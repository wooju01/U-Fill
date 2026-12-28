"""회원가입 관리자 승인제: users에 상태·관리자 플래그를 둔다.

Revision ID: 0020_users_approval
Revises: 0019_drug_safety_lookups
Create Date: 2026-12-28

- status: pending(대기)/approved(승인)/rejected(거절). 새로 가입하면 pending.
- is_admin: 관리자 플래그. 최초 관리자는 마이그레이션 뒤 수동 SQL 한 줄로 지정한다.
    UPDATE users SET is_admin = TRUE WHERE login_id = '<관리자ID>';
- 기존 가입자는 전원 승인으로 간주한다 (아래 UPDATE).
"""

import sqlalchemy as sa
from alembic import op

revision = "0020_users_approval"
down_revision = "0019_drug_safety_lookups"
branch_labels = None
depends_on = None

STATUS_CHECK = "ck_users_status_allowed"


def upgrade() -> None:
    with op.batch_alter_table("users") as batch:
        batch.add_column(sa.Column("status", sa.Text(), nullable=False, server_default="pending"))
        batch.add_column(sa.Column("is_admin", sa.Boolean(), nullable=False, server_default=sa.false()))
    op.create_check_constraint(
        STATUS_CHECK,
        "users",
        "status IN ('pending', 'approved', 'rejected')",
    )
    # 기존 가입자는 전원 승인 간주 (이 마이그레이션 이전에 가입한 행).
    op.execute("UPDATE users SET status = 'approved' WHERE status = 'pending'")


def downgrade() -> None:
    op.drop_constraint(STATUS_CHECK, "users", type_="check")
    with op.batch_alter_table("users") as batch:
        batch.drop_column("is_admin")
        batch.drop_column("status")
