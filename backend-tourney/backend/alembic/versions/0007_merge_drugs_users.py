"""약 검색 DB(지원님 0002~0006)와 로그인·복약(지훈님 0002~0006) 마이그레이션 합치기.

Revision ID: 0007_merge_drugs_users
Revises: 0006_drug_permit_status, 0006_mock_drug_seed
Create Date: 2026-12-09

- 두 갈래 모두 0001_initial에서 갈라졌다. 어느 쪽까지 올린 DB든 나머지 갈래를 마저 올린 뒤 여기서 만난다.
- 예전 mock 시드(0006_mock_drug_seed, source='mock' 약 8개)를 지운다. 내 약이 가리키고 있으면 약 번호만 비운다
  (내 약은 drug_name에 이름을 따로 적어 두므로 목록에는 그대로 남는다).
- 시드가 id를 직접 넣어 약 번호 순번이 뒤처졌을 수 있어 가장 큰 id로 맞춘다 (새 약 저장 때 id 중복 방지).
"""

import sqlalchemy as sa
from alembic import op

revision = "0007_merge_drugs_users"
down_revision = ("0006_drug_permit_status", "0006_mock_drug_seed")
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.execute(
        sa.text("UPDATE medications SET drug_id = NULL WHERE drug_id IN (SELECT id FROM drugs WHERE source = 'mock')")
    )
    op.execute(sa.text("DELETE FROM drugs WHERE source = 'mock'"))
    op.execute(
        sa.text("SELECT setval(pg_get_serial_sequence('drugs', 'id'), GREATEST((SELECT COALESCE(MAX(id), 0) FROM drugs), 1))")
    )


def downgrade() -> None:
    pass
