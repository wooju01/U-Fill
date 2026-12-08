"""F05 봉투 사진 분석 기록(ocr_jobs) 저장소. 원본 사진은 저장하지 않는다."""

from dataclasses import dataclass
from typing import Literal, Protocol

from sqlalchemy.orm import Session

from app.core.exceptions import NotImplementedYetError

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
    """ocr_jobs 테이블 저장소 자리."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def save(self, job: OcrJobRecord) -> None:
        raise NotImplementedYetError("ocr_jobs DB 저장소는 아직 구현되지 않았습니다.")
