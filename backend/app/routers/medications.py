"""F01 개인 복약 정보 등록·조회. 로그인이 필요하며 사용자별로 분리된다."""

from fastapi import APIRouter, Depends

from app.core.rate_limit import auth_rate_limit
from app.dependencies import current_user_dep, drugs_repo_dep, medications_repo_dep
from app.repositories.drugs import DrugsRepository
from app.schemas.auth import UserPublic
from app.schemas.medications import (
    MedicationCreate,
    MedicationImportRequest,
    MedicationImportResponse,
    MedicationListResponse,
    MedicationResponse,
)
from app.services import medications as service
from app.repositories.medications import MedicationsRepository

router = APIRouter(prefix="/api/v1/medications", tags=["F01 내 약 목록"])


@router.get("", response_model=MedicationListResponse)
def list_medications(
    repo: MedicationsRepository = Depends(medications_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> MedicationListResponse:
    return service.list_medications(repo, str(user.id))


@router.post("", response_model=MedicationResponse, status_code=201)
def add_medication(
    body: MedicationCreate,
    repo: MedicationsRepository = Depends(medications_repo_dep),
    # 약 카탈로그: MOCK_DRUG_DB=false면 DB(약 검색 데이터) — medications.drug_id 외래키와 같은 번호
    client: DrugsRepository = Depends(drugs_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> MedicationResponse:
    return service.add_medication(repo, client, str(user.id), body)


@router.post(
    "/import",
    response_model=MedicationImportResponse,
    status_code=201,
    dependencies=[Depends(auth_rate_limit("import"))],
)
def import_medications(
    body: MedicationImportRequest,
    repo: MedicationsRepository = Depends(medications_repo_dep),
    # 약 카탈로그: MOCK_DRUG_DB=false면 DB(약 검색 데이터) — medications.drug_id 외래키와 같은 번호
    client: DrugsRepository = Depends(drugs_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> MedicationImportResponse:
    """편집된 행을 저장한다. 11컬럼 해시로 사용자별 중복을 막는다."""
    return service.import_medications(repo, client, str(user.id), body)
