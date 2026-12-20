"""pgvector 컬럼 타입. 차원은 .env의 EMBEDDING_DIM을 따른다."""

from pgvector.sqlalchemy import Vector

from app.core.config import get_settings


def embedding_type() -> Vector:
    return Vector(get_settings().embedding_dim)
