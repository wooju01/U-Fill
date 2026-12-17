"""사용자 칸 user_id를 숫자로 (users.id와 같은 형식).

Revision ID: 0014_user_id_int
Revises: 0013_profile_to_user_id
Create Date: 2026-12-15

- medications·care_visits·privacy_consents·date_memos의 user_id를 VARCHAR(50) → INTEGER로 바꾼다.
- 양수만 받도록 CHECK (user_id > 0)를 건다. users.id에도 CHECK (id > 0)를 건다.
- 데이터는 그대로, 인덱스·유니크 제약은 DB가 다시 만든다.
- 숫자가 아니거나(로그인 전 시연용 'demo' 등) 0 이하인 값이 남아 있으면 오류로 멈추고 아무것도 바뀌지 않는다.
"""

import sqlalchemy as sa
from alembic import op

revision = "0014_user_id_int"
down_revision = "0013_profile_to_user_id"
branch_labels = None
depends_on = None

_TABLES = ("medications", "care_visits", "privacy_consents", "date_memos")


def upgrade() -> None:
    op.create_check_constraint("ck_users_id_positive", "users", "id > 0")
    for table in _TABLES:
        op.alter_column(
            table, "user_id",
            existing_type=sa.String(50), type_=sa.Integer(), existing_nullable=False,
            postgresql_using="user_id::integer",
        )
        op.create_check_constraint(f"ck_{table}_user_id_positive", table, "user_id > 0")


def downgrade() -> None:
    for table in _TABLES:
        op.drop_constraint(f"ck_{table}_user_id_positive", table, type_="check")
        op.alter_column(
            table, "user_id",
            existing_type=sa.Integer(), type_=sa.String(50), existing_nullable=False,
            postgresql_using="user_id::varchar",
        )
    op.drop_constraint("ck_users_id_positive", "users", type_="check")
