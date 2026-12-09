"""F05 봉투 사진 분석 기록(ocr_jobs) 저장소. 원본 사진은 저장하지 않는다."""

import uuid
from dataclasses import dataclass
from typing import Literal, Protocol

from sqlalchemy.exc import IntegrityError
from sqlalchemy.orm import Session

from app.db.models import OcrJob as DbOcrJob

OcrStatus = Literal["pending", "done", "failed"]


@dataclass(frozen=True)
class OcrJobRecord:
    job_id: str
    status: OcrStatus
    extracted_names: tuple[str, ...]
    error: str | None = None


class OcrJobsRepository(Protocol):
    def save(self, job: OcrJobRecord) -> None: ...


class InMemoryOcrJobsRepository:
    """mock 저장소."""

    def __init__(self) -> None:
        self.jobs: list[OcrJobRecord] = []

    def save(self, job: OcrJobRecord) -> None:
        self.jobs.append(job)


class SqlOcrJobsRepository:
    """ocr_jobs 테이블 저장소. job_id(hex)를 UUID PK로 쓴다. 같은 작업 저장은 멱등 처리한다."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def save(self, job: OcrJobRecord) -> None:
        self.session.add(
            DbOcrJob(
                id=uuid.UUID(hex=job.job_id),
                status=job.status,
                extracted_names=list(job.extracted_names),
                error=job.error,
            )
        )
        try:
            self.session.commit()
        except IntegrityError:
            # 이미 기록된 작업: 롤백하고 성공으로 본다
            self.session.rollback()
