"""사용자 칸 이름 profile_id → user_id.

Revision ID: 0013_profile_to_user_id
Revises: 0012_date_memos
Create Date: 2026-12-14

- medications·care_visits·privacy_consents·date_memos의 profile_id 칸 이름을 user_id로 바꾼다 (데이터는 그대로).
- 칸에 붙은 인덱스 이름(ix_<테이블>_profile_id)도 함께 바꾼다. 유니크 제약은 칸 이름을 따라가므로 이름 그대로 둔다.
"""

from alembic import op

revision = "0013_profile_to_user_id"
down_revision = "0012_date_memos"
branch_labels = None
depends_on = None

_TABLES = ("medications", "care_visits", "privacy_consents", "date_memos")


def upgrade() -> None:
    for table in _TABLES:
        op.alter_column(table, "profile_id", new_column_name="user_id")
        op.execute(f"ALTER INDEX IF EXISTS ix_{table}_profile_id RENAME TO ix_{table}_user_id")


def downgrade() -> None:
    for table in _TABLES:
        op.execute(f"ALTER INDEX IF EXISTS ix_{table}_user_id RENAME TO ix_{table}_profile_id")
        op.alter_column(table, "user_id", new_column_name="profile_id")
