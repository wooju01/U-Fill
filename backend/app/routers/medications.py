"""F01 개인 복약 정보 등록·조회. 로그인이 필요하며 사용자별로 분리된다."""

from fastapi import APIRouter, Depends

from app.core.rate_limit import auth_rate_limit
from app.dependencies import care_visits_repo_dep, caution_prefetch_dep, consent_forms_repo_dep, consents_repo_dep, current_user_dep, date_memos_repo_dep, drug_safety_dep, drugs_repo_dep, medications_repo_dep
from app.providers.drug_safety.base import DrugSafetyProvider
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.date_memos import DateMemosRepository
from app.repositories.consents import ConsentFormsRepository, ConsentsRepository
from app.repositories.drugs import DrugsRepository
from app.schemas.auth import UserPublic
from app.schemas.medication_cautions import MedicationCautionsResponse
from app.schemas.medications import (
    MedicationCreate,
    MedicationDateDeleteResponse,
    MedicationDeleteResponse,
    MedicationImportPdfRequest,
    MedicationImportPdfResponse,
    MedicationImportRequest,
    MedicationImportResponse,
    MedicationListResponse,
    MedicationResponse,
)
from app.schemas.care_visits import CareVisitCreate, CareVisitDeleteResponse, CareVisitListResponse, CareVisitResponse
from app.schemas.date_memos import DateMemoListResponse, DateMemoResponse, DateMemoUpsertRequest
from app.services import care_visits as care_service
from app.services import date_memos as memo_service
from app.services import consents as consent_service
from app.services import medication_cautions as caution_service
from app.services import medications as service
from app.repositories.medications import MedicationsRepository

router = APIRouter(prefix="/api/v1/medications", tags=["F01 내 약 목록"])


@router.get("", response_model=MedicationListResponse)
def list_medications(
    repo: MedicationsRepository = Depends(medications_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> MedicationListResponse:
    return service.list_medications(repo, str(user.id))


@router.get("/current", response_model=MedicationListResponse)
def list_current_medications(
    repo: MedicationsRepository = Depends(medications_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> MedicationListResponse:
    """오늘 먹는 약만 (약 검색 화면의 조합확인 목록). 복용 요약(F12)과 같은 기준."""
    return service.list_current_medications(repo, str(user.id))


@router.get("/cautions", response_model=MedicationCautionsResponse)
def medication_cautions(
    repo: MedicationsRepository = Depends(medications_repo_dep),
    client: DrugsRepository = Depends(drugs_repo_dep),
    safety: DrugSafetyProvider = Depends(drug_safety_dep),
    user: UserPublic = Depends(current_user_dep),
    retry: bool = False,
) -> MedicationCautionsResponse:
    """최근 한 달 동안 먹은 약의 복용 주의: 하루 용량·복용 기간·마약류·같은 성분.

    아직 받는 중인 약은 pending. retry는 전에 실패한 조회를 다시 시도한다(화면을 처음 펼칠 때·다시 확인하기).
    """
    if retry:
        safety.forget_failures()
    return caution_service.check_medications(repo, client, safety, str(user.id))


@router.get("/cautions/combinations", response_model=MedicationCautionsResponse)
def medication_caution_combinations(
    repo: MedicationsRepository = Depends(medications_repo_dep),
    client: DrugsRepository = Depends(drugs_repo_dep),
    safety: DrugSafetyProvider = Depends(drug_safety_dep),
    user: UserPublic = Depends(current_user_dep),
) -> MedicationCautionsResponse:
    """최근 한 달 동안 같은 날 먹은 약끼리의 병용금기·효능군 중복. 아직 받는 중인 약은 pending."""
    return caution_service.check_combinations(repo, client, safety, str(user.id))


@router.put("/{med_id}", response_model=MedicationResponse)
def update_medication(
    med_id: int,
    body: MedicationCreate,
    repo: MedicationsRepository = Depends(medications_repo_dep),
    client: DrugsRepository = Depends(drugs_repo_dep),
    user: UserPublic = Depends(current_user_dep),
    safety: DrugSafetyProvider | None = Depends(caution_prefetch_dep),
) -> MedicationResponse:
    """약 한 건을 고친다. 남의 약은 404."""
    result = service.update_medication(repo, client, str(user.id), med_id, body)
    caution_service.prefetch(repo, client, safety, str(user.id))
    return result


@router.delete("/by-date/{day}", response_model=MedicationDateDeleteResponse)
def delete_by_date(
    day: str,
    meds_repo: MedicationsRepository = Depends(medications_repo_dep),
    visits_repo: CareVisitsRepository = Depends(care_visits_repo_dep),
    memos_repo: DateMemosRepository = Depends(date_memos_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> MedicationDateDeleteResponse:
    """그날 약·진찰·메모를 지운다. 사용자별로만 지운다."""
    return service.delete_by_date(meds_repo, visits_repo, memos_repo, str(user.id), day)


@router.delete("/{med_id}", response_model=MedicationDeleteResponse)
def delete_medication(
    med_id: int,
    repo: MedicationsRepository = Depends(medications_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> MedicationDeleteResponse:
    """약 한 건을 지운다. 남의 약은 404."""
    return service.delete_medication(repo, str(user.id), med_id)


@router.get("/date-memos", response_model=DateMemoListResponse)
def list_date_memos(
    repo: DateMemosRepository = Depends(date_memos_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> DateMemoListResponse:
    """일자별 메모 목록. 사용자별로 분리된다."""
    return memo_service.list_date_memos(repo, str(user.id))


@router.put("/date-memos/{memo_date}", response_model=DateMemoResponse)
def upsert_date_memo(
    memo_date: str,
    body: DateMemoUpsertRequest,
    repo: DateMemosRepository = Depends(date_memos_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> DateMemoResponse:
    """일자별 메모를 쓴다. 빈 글이면 지운다."""
    return memo_service.upsert_date_memo(repo, str(user.id), memo_date, body.text)


@router.get("/visits", response_model=CareVisitListResponse)
def list_care_visits(
    repo: CareVisitsRepository = Depends(care_visits_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> CareVisitListResponse:
    """저장된 진찰 기록 목록. 사용자별로 분리된다."""
    return care_service.list_visits(repo, str(user.id))


@router.post("/visits", response_model=CareVisitResponse, status_code=201)
def add_care_visit(
    body: CareVisitCreate,
    repo: CareVisitsRepository = Depends(care_visits_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> CareVisitResponse:
    """진찰 기록 1건을 직접 등록한다. 사용자별로 저장된다."""
    return care_service.add_visit(repo, str(user.id), body)


@router.put("/visits/{visit_id}", response_model=CareVisitResponse)
def update_care_visit(
    visit_id: int,
    body: CareVisitCreate,
    repo: CareVisitsRepository = Depends(care_visits_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> CareVisitResponse:
    """진찰 기록 1건을 고친다. 남의 기록은 404."""
    return care_service.update_visit(repo, str(user.id), visit_id, body)


@router.delete("/visits/{visit_id}", response_model=CareVisitDeleteResponse)
def delete_care_visit(
    visit_id: int,
    repo: CareVisitsRepository = Depends(care_visits_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> CareVisitDeleteResponse:
    """진찰 기록 1건을 지운다. 남의 기록은 404."""
    return care_service.delete_visit(repo, str(user.id), visit_id)


@router.post("", response_model=MedicationResponse, status_code=201)
def add_medication(
    body: MedicationCreate,
    repo: MedicationsRepository = Depends(medications_repo_dep),
    # 약 카탈로그: MOCK_DRUG_DB=false면 DB(약 검색 데이터) — medications.drug_id 외래키와 같은 번호
    client: DrugsRepository = Depends(drugs_repo_dep),
    user: UserPublic = Depends(current_user_dep),
    safety: DrugSafetyProvider | None = Depends(caution_prefetch_dep),
) -> MedicationResponse:
    result = service.add_medication(repo, client, str(user.id), body)
    caution_service.prefetch(repo, client, safety, str(user.id))
    return result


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
    safety: DrugSafetyProvider | None = Depends(caution_prefetch_dep),
) -> MedicationImportResponse:
    """편집된 행을 저장한다. 11컬럼 해시로 사용자별 중복을 막는다."""
    result = service.import_medications(repo, client, str(user.id), body)
    caution_service.prefetch(repo, client, safety, str(user.id))
    return result


@router.post(
    "/import-pdf",
    response_model=MedicationImportPdfResponse,
    status_code=201,
    dependencies=[Depends(auth_rate_limit("import"))],
)
def import_medications_pdf(
    body: MedicationImportPdfRequest,
    repo: MedicationsRepository = Depends(medications_repo_dep),
    visits_repo: CareVisitsRepository = Depends(care_visits_repo_dep),
    consents_repo: ConsentsRepository = Depends(consents_repo_dep),
    forms_repo: ConsentFormsRepository = Depends(consent_forms_repo_dep),
    # 약 카탈로그: MOCK_DRUG_DB=false면 DB(약 검색 데이터) — medications.drug_id 외래키와 같은 번호
    client: DrugsRepository = Depends(drugs_repo_dep),
    user: UserPublic = Depends(current_user_dep),
    safety: DrugSafetyProvider | None = Depends(caution_prefetch_dep),
) -> MedicationImportPdfResponse:
    """내 진료정보 열람 PDF에서 뽑은 투약·진료 행을 따로 저장한다. 투약은 11컬럼 해시, 진료는 5컬럼 해시로 중복을 막는다."""
    # 동의 버전이 다르면 여기서 422로 막고 행은 하나도 저장하지 않는다
    user_id = str(user.id)
    consent_service.require_consent(
        forms_repo, consents_repo, user_id, consent_service.HEALTH_INFO_KEY, body.consent_version.strip()
    )
    # 요청 검사가 빈 목록을 막으므로 doses·visits 중 하나는 반드시 있다 (둘 다 비면 422)
    if body.doses:
        dose_items, dose_skipped, dose_duplicates = service.import_pdf_doses(
            repo, client, str(user.id), body.doses
        )
        caution_service.prefetch(repo, client, safety, str(user.id))
    else:
        dose_items, dose_skipped, dose_duplicates = [], [], []
    if body.visits:
        visit_result = care_service.import_visits(visits_repo, str(user.id), body.visits)
        visit_items, visit_skipped, visit_duplicates = (
            visit_result.items,
            visit_result.skipped,
            visit_result.duplicates,
        )
    else:
        visit_items, visit_skipped, visit_duplicates = [], [], []
    return MedicationImportPdfResponse(
        dose_items=dose_items,
        dose_skipped=dose_skipped,
        dose_duplicates=dose_duplicates,
        visit_items=visit_items,
        visit_skipped=visit_skipped,
        visit_duplicates=visit_duplicates,
    )
