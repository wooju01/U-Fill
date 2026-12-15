"""민감정보 수집·이용 동의. 저장소는 인자로 받아 FastAPI·DB와 분리한다.

동의서 제목·전문·버전은 서버(여기)에만 두고 화면은 GET /api/v1/consents/{key}로 받아 보여 준다
(예전엔 화면과 서버에 버전을 따로 적어 반드시 같게 맞춰야 했다).
"""

import threading
from dataclasses import dataclass
from datetime import datetime, timezone

from app.core.exceptions import AppError, NotFoundError
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.consents import ConsentsRepository
from app.repositories.medications import MedicationsRepository
from app.schemas.consents import PrivacyConsent


@dataclass(frozen=True)
class ConsentForm:
    key: str
    version: str  # 동의서 시행일. 내용을 바꾸면 올린다 (사용자는 다시 동의)
    title: str
    text: str


# 건강정보 저장 동의 하나로 심평원 PDF 가져오기·약 봉투 사진을 함께 받는다 (2026-12-14 합침, 예전 키 hira_pdf_import)
HEALTH_INFO_KEY = "health_info"

_HEALTH_INFO_TEXT = """U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
복약 내역 등록·조회(심평원 진료정보 가져오기, 약 봉투 사진), 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공

2. 수집 항목
- 심평원 진료정보: 진료일자, 진료기관·진료과, 입원·외래 구분, 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액), 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수
- 약 봉투 사진: 사진에서 읽은 약 이름, 복용방법(1회 양·하루 횟수·일수·복용 시간), 조제일자

3. 민감정보 고지
위 항목 중 상병·처방·복약 정보는 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
서비스 이용 기간(회원 탈퇴 시 지체 없이 파기). 심평원 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다. 약 봉투 사진 원본과 사진에서 읽은 글자 전체(환자 이름·병원·약국 정보 포함)는 저장하지 않습니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 진료정보 가져오기와 약 봉투 사진 결과 자동 저장을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보를 삭제합니다.

시행일: 2026년 12월 14일 / U-Fill (수업 프로젝트)"""

FORMS: dict[str, ConsentForm] = {
    HEALTH_INFO_KEY: ConsentForm(
        key=HEALTH_INFO_KEY,
        version="2026-12-14",
        title="민감정보(건강정보) 수집·이용 동의서",
        text=_HEALTH_INFO_TEXT,
    ),
}


def get_form(consent_key: str) -> ConsentForm:
    form = FORMS.get(consent_key)
    if form is None:
        raise NotFoundError(f"없는 동의서예요: {consent_key}")
    return form


def has_consent(repo: ConsentsRepository, user_id: str, consent_key: str) -> bool:
    """지금 버전의 동의서에 동의했는지 (예전 버전에만 동의했으면 False — 다시 받는다)."""
    return repo.get(user_id, consent_key, get_form(consent_key).version) is not None


_add_lock = threading.Lock()


def require_consent(
    repo: ConsentsRepository,
    user_id: str,
    consent_key: str,
    version: str,
) -> PrivacyConsent:
    """버전을 확인하고 동의 기록을 남긴다. 버전이 다르면 422, 같은 기록이 있으면 그대로 둔다."""
    if version != get_form(consent_key).version:
        raise AppError("INVALID_REQUEST", "동의서가 바뀌었습니다. 새로 고침 뒤 다시 동의하세요.", 422)
    with _add_lock:
        existing = repo.get(user_id, consent_key, version)
        if existing is not None:
            return existing
        now = datetime.now(timezone.utc)
        return repo.add(
            PrivacyConsent(
                id=repo.next_id(),
                user_id=user_id,
                consent_key=consent_key,
                version=version,
                agreed_at=now,
                created_at=now,
            )
        )


def withdraw_consent(
    repo: ConsentsRepository,
    meds_repo: MedicationsRepository,
    visits_repo: CareVisitsRepository,
    user_id: str,
    consent_key: str,
) -> dict:
    """동의 철회: 약속대로 저장된 진료·투약 정보를 함께 지운다. 없으면 0건으로 성공한다."""
    get_form(consent_key)  # 없는 동의서면 404
    with _add_lock:
        deleted_meds = meds_repo.delete_all(user_id)
        deleted_visits = visits_repo.delete_all(user_id)
        repo.delete(user_id, consent_key)
    return {"deleted_medications": deleted_meds, "deleted_visits": deleted_visits}
