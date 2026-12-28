"""병용금기(0008_drug_combo_taboos)와 채팅 대화 기록(0008_chat_history) 갈래를 합친다

두 작업이 같은 날 0007 다음에 각자 0008을 만들었다. 합치기만 하고 바꾸는 것은 없다
(어느 쪽까지 올린 DB든 `alembic upgrade head`로 나머지 갈래가 올라간다).

Revision ID: 0009_merge_combo_chat
Revises: 0008_drug_combo_taboos, 0008_chat_history
Create Date: 2026-12-10
"""

revision = "0009_merge_combo_chat"
down_revision = ("0008_drug_combo_taboos", "0008_chat_history")
branch_labels = None
depends_on = None


def upgrade() -> None:
    pass


def downgrade() -> None:
    pass
