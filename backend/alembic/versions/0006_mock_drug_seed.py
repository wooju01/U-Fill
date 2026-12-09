"""(비움) 약 카탈로그 mock 시드 — 실제 약 데이터(약 검색 DB)를 쓰게 되어 넣지 않는다.

Revision ID: 0006_mock_drug_seed
Revises: 0005_names_and_revoked_sessions
Create Date: 2026-12-09

이미 이 리비전까지 올린 DB가 있어 리비전은 남겨 둔다. 예전에 넣은 시드 행은 0007_merge_drugs_users가 지운다.
"""

revision = "0006_mock_drug_seed"
down_revision = "0005_names_and_revoked_sessions"
branch_labels = None
depends_on = None


def upgrade() -> None:
    pass


def downgrade() -> None:
    pass
