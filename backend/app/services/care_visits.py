"""진료(기본진료정보) 가져오기. 저장소는 인자로 받아 FastAPI·DB와 분리한다."""

import hashlib
import threading
import unicodedata
from datetime import datetime, timezone

from app.core.exceptions import AppError, NotFoundError
from app.repositories.care_visits import CareVisitsRepository
from app.schemas.care_visits import (
    CareVisit,
    CareVisitCreate,
    CareVisitDeleteResponse,
    CareVisitImportResponse,
    CareVisitImportRow,
    CareVisitListResponse,
    CareVisitResponse,
)


def list_visits(repo: CareVisitsRepository, profile_id: str) -> CareVisitListResponse:
    """저장된 진찰 기록을 그대로 돌려준다."""
    return CareVisitListResponse(profile_id=profile_id, items=repo.list(profile_id))


def add_visit(repo: CareVisitsRepository, profile_id: str, data: CareVisitCreate) -> CareVisitResponse:
    """진찰 1건을 직접 등록한다. 날짜·병원·상병이 다 있어야 한다."""
    values = data.model_dump()
    if not values["visit_date"].strip() or not values["institution"].strip() or not values["disease_name"].strip():
        raise AppError("INVALID_REQUEST", "날짜·병원·상병명을 모두 입력하세요.", 422)
    with _add_lock:
        visit = CareVisit(
            id=repo.next_id(),
            profile_id=profile_id,
            visit_date=values["visit_date"].strip(),
            institution=values["institution"].strip(),
            department=values["department"].strip(),
            visit_type=values["visit_type"].strip(),
            disease_code=values["disease_code"].strip(),
            disease_name=values["disease_name"].strip(),
            visit_days=values["visit_days"].strip(),
            total_cost="",
            benefit_amount="",
            self_cost="",
            row_hash=visit_row_hash(values),
            created_at=datetime.now(timezone.utc),
        )
        return CareVisitResponse(item=repo.add(visit))


def _own_or_404(repo: CareVisitsRepository, profile_id: str, visit_id: int) -> CareVisit:
    visit = repo.get(profile_id, visit_id)
    if visit is None:
        raise NotFoundError(f"진찰 기록을 찾을 수 없습니다: {visit_id}")
    return visit


def update_visit(
    repo: CareVisitsRepository, profile_id: str, visit_id: int, data: CareVisitCreate
) -> CareVisitResponse:
    """진찰 1건을 고친다. 금액·등록시각은 그대로 둔다."""
    with _add_lock:
        old = _own_or_404(repo, profile_id, visit_id)
        values = {**old.model_dump(), **data.model_dump()}
        if not values["visit_date"].strip() or not values["institution"].strip() or not values["disease_name"].strip():
            raise AppError("INVALID_REQUEST", "날짜·병원·상병명을 모두 입력하세요.", 422)
        new = old.model_copy(
            update={
                "visit_date": values["visit_date"].strip(),
                "institution": values["institution"].strip(),
                "department": values["department"].strip(),
                "visit_type": values["visit_type"].strip(),
                "disease_code": values["disease_code"].strip(),
                "disease_name": values["disease_name"].strip(),
                "visit_days": values["visit_days"].strip(),
                "row_hash": visit_row_hash(values),
            }
        )
        return CareVisitResponse(item=repo.update(new))


def delete_visit(repo: CareVisitsRepository, profile_id: str, visit_id: int) -> CareVisitDeleteResponse:
    """진찰 1건을 지운다."""
    with _add_lock:
        _own_or_404(repo, profile_id, visit_id)
        repo.delete(profile_id, visit_id)
        return CareVisitDeleteResponse(deleted_id=visit_id)

# id 발급→저장을 한 번에 묶는다 (메모리 저장소용. 실DB는 시퀀스·제약이 담당).
_add_lock = threading.Lock()

# 해시 입력 순서 (고정). 진료일자·기관·상병코드·내원일수·본인부담액을 공백 정리해 합친다.
_HASH_FIELDS = (
    "visit_date",
    "institution",
    "disease_code",
    "visit_days",
    "self_cost",
)


def visit_row_hash(values: dict) -> str:
    """한 행 5컬럼을 하나의 문자열로 합쳐 해시한다 (중복 감지용)."""
    # NFC 정규화: 자모 분리형(NFD)으로 보내도 같은 행으로 본다
    joined = "|".join(
        unicodedata.normalize("NFC", " ".join(str(values.get(f, "")).split())) for f in _HASH_FIELDS
    )
    return hashlib.sha256(joined.encode("utf-8")).hexdigest()


def import_visits(
    repo: CareVisitsRepository,
    profile_id: str,
    rows: list[CareVisitImportRow],
) -> CareVisitImportResponse:
    """편집된 진료 행을 저장한다. 같은 해시는 한 번만, 빈 상병명·기관 행은 건너뛴다."""
    if not rows:
        raise AppError("INVALID_REQUEST", "저장할 행이 없습니다.", 422)
    items: list[CareVisit] = []
    skipped: list[int] = []
    duplicates: list[str] = []
    seen: set[str] = set()
    with _add_lock:
        existing = {v.row_hash for v in repo.list(profile_id) if v.row_hash}
        for index, row in enumerate(rows, start=1):
            values = row.model_dump()
            if not values["disease_name"].strip() and not values["institution"].strip():
                skipped.append(index)
                continue
            digest = visit_row_hash(values)
            if digest in existing or digest in seen:
                label = values["disease_name"].strip() or values["institution"].strip()
                duplicates.append(label[:200])
                continue
            seen.add(digest)
            items.append(
                repo.add(
                    CareVisit(
                        id=repo.next_id(),
                        profile_id=profile_id,
                        visit_date=values["visit_date"].strip(),
                        institution=values["institution"].strip(),
                        department=values["department"].strip(),
                        visit_type=values["visit_type"].strip(),
                        disease_code=values["disease_code"].strip(),
                        disease_name=values["disease_name"].strip(),
                        visit_days=values["visit_days"].strip(),
                        total_cost=values["total_cost"].strip(),
                        benefit_amount=values["benefit_amount"].strip(),
                        self_cost=values["self_cost"].strip(),
                        row_hash=digest,
                        created_at=datetime.now(timezone.utc),
                    )
                )
            )
    return CareVisitImportResponse(items=items, skipped=skipped, duplicates=duplicates)
