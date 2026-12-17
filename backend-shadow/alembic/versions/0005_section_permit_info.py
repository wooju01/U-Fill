"""drug_sections 항목 종류에 '허가정보' 추가 (동물용 약 허가 현황 CSV)

Revision ID: 0005_section_permit_info
Revises: 0004_drug_dur_fields
Create Date: 2026-12-09
"""

from alembic import op

revision = "0005_section_permit_info"
down_revision = "0004_drug_dur_fields"
branch_labels = None
depends_on = None

OLD = ("효능", "사용법", "주의사항", "상호작용", "부작용", "보관법")
NEW = OLD + ("허가정보",)


def _check(values: tuple[str, ...]) -> str:
    return f"section_type IN ({', '.join(repr(v) for v in values)})"


def upgrade() -> None:
    op.drop_constraint("ck_drug_sections_type", "drug_sections", type_="check")
    op.create_check_constraint("ck_drug_sections_type", "drug_sections", _check(NEW))


def downgrade() -> None:
    op.execute("DELETE FROM drug_sections WHERE section_type = '허가정보'")
    op.drop_constraint("ck_drug_sections_type", "drug_sections", type_="check")
    op.create_check_constraint("ck_drug_sections_type", "drug_sections", _check(OLD))
