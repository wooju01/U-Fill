"""약 카탈로그 mock 시드 (실DB 전환용 자리 데이터, 공공데이터 연동 후 교체).

Revision ID: 0006_mock_drug_seed
Revises: 0005_names_and_revoked_sessions
Create Date: 2026-12-09
"""

import sqlalchemy as sa
from alembic import op

revision = "0006_mock_drug_seed"
down_revision = "0005_names_and_revoked_sessions"
branch_labels = None
depends_on = None

# app/providers/public_data/mock.py의 MOCK_DRUGS와 같은 내용 (FK용 자리 데이터)
_SEED = [
    (1, "human", "해열진통정 500mg (예시)", "예시제약", "MOCK00001"),
    (2, "human", "종합감기시럽 (예시)", "예시제약", "MOCK00002"),
    (3, "human", "항응고정 (예시)", "예시제약", "MOCK00003"),
    (4, "human", "소염진통정 (예시)", "예시제약", "MOCK00004"),
    (11, "animal", "반려견 구충정 (예시)", "예시제약", "MOCK00011"),
    (12, "animal", "반려묘 외부기생충 스팟온 (예시)", "예시제약", "MOCK00012"),
    (21, "supplement", "비타민C 1000 (예시)", "예시제약", "MOCK00021"),
    (22, "supplement", "오메가3 (예시)", "예시제약", "MOCK00022"),
]


def upgrade() -> None:
    for id_, kind, name, company, code in _SEED:
        op.execute(
            sa.text(
                "INSERT INTO drugs (id, kind, product_name, company_name, item_code, source)"
                " VALUES (:id, :kind, :name, :company, :code, 'mock')"
                " ON CONFLICT (id) DO NOTHING"
            ).bindparams(id=id_, kind=kind, name=name, company=company, code=code)
        )


def downgrade() -> None:
    op.execute(sa.text("DELETE FROM drugs WHERE source = 'mock'"))
