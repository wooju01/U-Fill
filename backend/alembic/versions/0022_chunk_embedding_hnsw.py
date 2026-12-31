"""의미 검색용 벡터 인덱스(HNSW).

Revision ID: 0022_chunk_embedding_hnsw
Revises: 0021_analysis_photos
Create Date: 2026-12-31

- 글 조각이 8만 개를 넘으면 전부 견주는 데 약 1초가 걸려, 가까운 조각을 인덱스로 먼저 뽑는다(PgVectorRetriever._nearest).
- halfvec(반정밀도) 식 인덱스라 크기가 절반이다. 검색 SQL의 ORDER BY 식이 이 식과 같아야 쓰인다.
- 만드는 동안 약 저장(쓰기)만 잠깐 기다리고 검색(읽기)은 된다. 조각 8만 개에 약 30초(실측).
"""

from alembic import op

from app.core.config import get_settings

revision = "0022_chunk_embedding_hnsw"
down_revision = "0021_analysis_photos"
branch_labels = None
depends_on = None


def upgrade() -> None:
    dim = int(get_settings().embedding_dim)
    # 기본 64MB면 그래프가 메모리에 다 안 들어가 훨씬 오래 걸린다. 이 트랜잭션에서만 늘린다
    op.execute("SET LOCAL maintenance_work_mem = '512MB'")
    op.execute(
        "CREATE INDEX IF NOT EXISTS ix_drug_chunks_embedding_hnsw ON drug_chunks "
        f"USING hnsw ((embedding::halfvec({dim})) halfvec_cosine_ops)"
    )


def downgrade() -> None:
    op.execute("DROP INDEX IF EXISTS ix_drug_chunks_embedding_hnsw")
