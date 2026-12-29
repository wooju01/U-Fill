"""민감정보 동의 기록 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현."""

from datetime import datetime, timezone
from typing import Protocol

from sqlalchemy import delete as sql_delete
from sqlalchemy import select
from sqlalchemy.orm import Session

from app.db.models import ConsentForm as DbConsentForm
from app.db.models import PrivacyConsent as DbPrivacyConsent
from app.schemas.consents import ConsentForm, PrivacyConsent


class ConsentsRepository(Protocol):
    """동의 기록 저장소 인터페이스."""

    def get(self, user_id: str, consent_key: str, version: str) -> PrivacyConsent | None: ...
    def add(self, consent: PrivacyConsent) -> PrivacyConsent: ...
    def delete(self, user_id: str, consent_key: str) -> int: ...
    def delete_user(self, user_id: str) -> int: ...
    def next_id(self) -> int: ...


class InMemoryConsentsRepository:
    """mock 저장소. 서버를 재시작하면 초기화된다."""

    def __init__(self) -> None:
        self._items: list[PrivacyConsent] = []

    def get(self, user_id: str, consent_key: str, version: str) -> PrivacyConsent | None:
        return next(
            (
                c
                for c in self._items
                if c.user_id == user_id and c.consent_key == consent_key and c.version == version
            ),
            None,
        )

    def add(self, consent: PrivacyConsent) -> PrivacyConsent:
        self._items.append(consent)
        return consent

    def delete(self, user_id: str, consent_key: str) -> int:
        kept = [c for c in self._items
                if not (c.user_id == user_id and c.consent_key == consent_key)]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed

    def delete_user(self, user_id: str) -> int:
        kept = [c for c in self._items if c.user_id != user_id]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed

    def next_id(self) -> int:
        return max((c.id for c in self._items), default=0) + 1


class SqlConsentsRepository:
    """privacy_consents 테이블 저장소. id는 DB 자동 번호를 쓴다.

    user_id는 DB에서 숫자(users.id와 같은 형식), 서비스에서는 다른 저장소처럼 글자라 여기서 바꾼다.
    """

    def __init__(self, session: Session) -> None:
        self.session = session

    def get(self, user_id: str, consent_key: str, version: str) -> PrivacyConsent | None:
        row = self.session.scalars(
            select(DbPrivacyConsent).where(
                DbPrivacyConsent.user_id == int(user_id),
                DbPrivacyConsent.consent_key == consent_key,
                DbPrivacyConsent.version == version,
            )
        ).first()
        if row is None:
            return None
        return PrivacyConsent(
            id=row.id,
            user_id=str(row.user_id),
            consent_key=row.consent_key,
            version=row.version,
            agreed_at=row.agreed_at,
            created_at=row.created_at,
        )

    def add(self, consent: PrivacyConsent) -> PrivacyConsent:
        now = datetime.now(timezone.utc)
        row = DbPrivacyConsent(
            user_id=int(consent.user_id),
            consent_key=consent.consent_key,
            version=consent.version,
            agreed_at=now,
            created_at=now,
        )
        self.session.add(row)
        self.session.commit()
        self.session.refresh(row)
        return PrivacyConsent(
            id=row.id,
            user_id=str(row.user_id),
            consent_key=row.consent_key,
            version=row.version,
            agreed_at=row.agreed_at,
            created_at=row.created_at,
        )

    def delete(self, user_id: str, consent_key: str) -> int:
        res = self.session.execute(
            sql_delete(DbPrivacyConsent).where(
                DbPrivacyConsent.user_id == int(user_id),
                DbPrivacyConsent.consent_key == consent_key,
            )
        )
        self.session.commit()
        return res.rowcount or 0

    def delete_user(self, user_id: str) -> int:
        res = self.session.execute(
            sql_delete(DbPrivacyConsent).where(DbPrivacyConsent.user_id == int(user_id))
        )
        self.session.commit()
        return res.rowcount or 0

    def next_id(self) -> int:
        # SQL 추가는 DB 자동 번호를 쓰므로 이 값은 자리표시자다.
        return 0


# 새 DB에 처음 넣는 동의서 전문 (마이그레이션 0015·0016·0021이 같은 행을 넣는다, 가장 새 버전을 쓴다).
# 실행 중 출처는 항상 DB이며 여기는 메모리 저장소·테스트 부팅용 씨앗이다.
SEED_FORMS: list[ConsentForm] = [
    ConsentForm(
        key="health_info",
        version="2026-12-14",
        title="민감정보(건강정보) 수집·이용 동의서",
        intro="""이 동의는 일회성 승인이 아니라 U-Fill을 사용하는 동안 계속 유효하며, 철회하기 전까지 유지됩니다.""",
        text="""U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
U-Fill을 사용하는 동안 아래 목적으로 건강정보를 계속 수집·이용합니다: 복약 내역 등록·조회(심평원 진료정보 가져오기, 약 봉투 사진), 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공. 서비스 이용 중 새로 등록·가져오는 기록은 같은 목적을 위해 별도 동의 없이 계속 수집·이용됩니다.

2. 수집 항목
- 심평원 진료정보: 진료일자, 진료기관·진료과, 입원·외래 구분, 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액), 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수
- 약 봉투 사진: 사진에서 읽은 약 이름, 복용방법(1회 양·하루 횟수·일수·복용 시간), 조제일자

3. 민감정보 고지
위 항목 중 상병·처방·복약 정보는 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
위 정보는 U-Fill 서비스 이용이 이어지는 동안 보관됩니다(회원 탈퇴 시 지체 없이 파기). 심평원 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다. 약 봉투 사진 원본과 사진에서 읽은 글자 전체(환자 이름·병원·약국 정보 포함)는 저장하지 않으며, 서비스 이용에 필요한 복약 정보만 계속 저장·이용합니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 진료정보 가져오기와 약 봉투 사진 결과 자동 저장을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보를 삭제합니다. 동의 내용이 바뀌면 새 버전에 다시 동의해야 합니다.

시행일: 2026년 12월 14일 / U-Fill (수업 프로젝트)""",
        caution_key="동의 거부 및 철회",
        caution_text="""언제든 동의를 거부하거나 철회할 수 있습니다. 거부 시 진료정보 가져오기와 약 봉투 사진 결과 자동 저장을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보를 모두 삭제합니다.""",
    ),
    # 2026-12-16: AI 채팅에 올린 사진(보기용으로 줄인 사진)을 대화와 함께 저장 — 2·3·4·5번과 주의 문구가 바뀜
    ConsentForm(
        key="health_info",
        version="2026-12-16",
        title="민감정보(건강정보) 수집·이용 동의서",
        intro="""이 동의는 일회성 승인이 아니라 U-Fill을 사용하는 동안 계속 유효하며, 철회하기 전까지 유지됩니다.""",
        text="""U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
U-Fill을 사용하는 동안 아래 목적으로 건강정보를 계속 수집·이용합니다: 복약 내역 등록·조회(심평원 진료정보 가져오기, 약 봉투 사진), 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공, AI 채팅에서 어떤 사진으로 질문했는지 다시 보기. 서비스 이용 중 새로 등록·가져오는 기록은 같은 목적을 위해 별도 동의 없이 계속 수집·이용됩니다.

2. 수집 항목
- 심평원 진료정보: 진료일자, 진료기관·진료과, 입원·외래 구분, 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액), 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수
- 약 봉투 사진: 사진에서 읽은 약 이름, 복용방법(1회 양·하루 횟수·일수·복용 시간), 조제일자
- AI 채팅에 올린 사진: 보기용으로 줄인 사진(사진에 적힌 환자 이름·병원·약국 정보가 함께 담길 수 있음), 대화 기록과 함께 저장

3. 민감정보 고지
위 항목 중 상병·처방·복약 정보와 채팅에 올린 사진은 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
위 정보는 U-Fill 서비스 이용이 이어지는 동안 보관됩니다(회원 탈퇴 시 지체 없이 파기). 심평원 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다. 약 봉투 화면에 올린 사진 원본과 사진에서 읽은 글자 전체(환자 이름·병원·약국 정보 포함)는 저장하지 않으며, 서비스 이용에 필요한 복약 정보만 계속 저장·이용합니다. AI 채팅에 올린 사진은 원본이 아니라 보기용으로 줄인 사진만 대화와 함께 저장하며, 그 대화를 지우거나 동의를 철회하거나 회원 탈퇴하면 함께 삭제합니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 진료정보 가져오기, 약 봉투 사진 결과 자동 저장, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 채팅에 올린 사진을 삭제합니다. 동의 내용이 바뀌면 새 버전에 다시 동의해야 합니다.

시행일: 2026년 12월 16일 / U-Fill (수업 프로젝트)""",
        caution_key="동의 거부 및 철회",
        caution_text="""언제든 동의를 거부하거나 철회할 수 있습니다. 거부 시 진료정보 가져오기, 약 봉투 사진 결과 자동 저장, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 채팅에 올린 사진을 모두 삭제합니다.""",
    ),
    # 2026-12-29: 알약·약봉투 검색 화면에서 분석한 사진(보기용으로 줄인 사진)도 저장 — 1·2·3·4·5번과 주의 문구가 바뀜
    ConsentForm(
        key="health_info",
        version="2026-12-29",
        title="민감정보(건강정보) 수집·이용 동의서",
        intro="""이 동의는 일회성 승인이 아니라 U-Fill을 사용하는 동안 계속 유효하며, 철회하기 전까지 유지됩니다.""",
        text="""U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
U-Fill을 사용하는 동안 아래 목적으로 건강정보를 계속 수집·이용합니다: 복약 내역 등록·조회(심평원 진료정보 가져오기, 약 봉투 사진), 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공, AI 채팅에서 어떤 사진으로 질문했는지 다시 보기, 약 봉투·알약 사진 분석 기록 보관. 서비스 이용 중 새로 등록·가져오는 기록은 같은 목적을 위해 별도 동의 없이 계속 수집·이용됩니다.

2. 수집 항목
- 심평원 진료정보: 진료일자, 진료기관·진료과, 입원·외래 구분, 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액), 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수
- 약 봉투 사진: 사진에서 읽은 약 이름, 복용방법(1회 양·하루 횟수·일수·복용 시간), 조제일자
- 약 봉투·알약 사진 화면에서 분석한 사진: 보기용으로 줄인 사진(약 봉투 사진에는 환자 이름·병원·약국 정보가 함께 담길 수 있음)
- AI 채팅에 올린 사진: 보기용으로 줄인 사진(사진에 적힌 환자 이름·병원·약국 정보가 함께 담길 수 있음), 대화 기록과 함께 저장

3. 민감정보 고지
위 항목 중 상병·처방·복약 정보와 분석·채팅에 올린 사진은 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
위 정보는 U-Fill 서비스 이용이 이어지는 동안 보관됩니다(회원 탈퇴 시 지체 없이 파기). 심평원 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다. 약 봉투·알약 사진 화면과 AI 채팅에 올린 사진은 원본이 아니라 보기용으로 줄인 사진만 저장하고, 사진에서 읽은 글자 전체(환자 이름·병원·약국 정보 포함)는 저장하지 않습니다. 저장한 사진은 동의를 철회하거나 회원 탈퇴하면 함께 삭제하며, 채팅에 올린 사진은 그 대화를 지울 때도 삭제합니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 진료정보 가져오기, 약 봉투·알약 사진 분석, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 분석·채팅에 올린 사진을 삭제합니다. 동의 내용이 바뀌면 새 버전에 다시 동의해야 합니다.

시행일: 2026년 12월 29일 / U-Fill (수업 프로젝트)""",
        caution_key="동의 거부 및 철회",
        caution_text="""언제든 동의를 거부하거나 철회할 수 있습니다. 거부 시 진료정보 가져오기, 약 봉투·알약 사진 분석, AI 채팅 사진 분석을 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보와 분석·채팅에 올린 사진을 모두 삭제합니다.""",
    ),
]


class ConsentFormsRepository(Protocol):
    """동의서 전문 저장소 인터페이스. 키마다 가장 새 버전을 돌려준다."""

    def get(self, consent_key: str) -> ConsentForm | None: ...


class InMemoryConsentFormsRepository:
    """mock 저장소. 씨앗으로 시작하며 서버를 재시작하면 초기화된다."""

    def __init__(self, seed: list[ConsentForm] | None = None) -> None:
        self._items: list[ConsentForm] = list(seed if seed is not None else SEED_FORMS)

    def get(self, consent_key: str) -> ConsentForm | None:
        mine = [f for f in self._items if f.key == consent_key]
        return max(mine, key=lambda f: f.version) if mine else None


class SqlConsentFormsRepository:
    """consent_forms 테이블 저장소."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def get(self, consent_key: str) -> ConsentForm | None:
        row = self.session.scalars(
            select(DbConsentForm)
            .where(DbConsentForm.consent_key == consent_key)
            .order_by(DbConsentForm.version.desc())
        ).first()
        if row is None:
            return None
        return ConsentForm(
            key=row.consent_key,
            version=row.version,
            title=row.title,
            intro=row.intro or "",
            text=row.text or "",
            caution_key=row.caution_key or "",
            caution_text=row.caution_text or "",
        )
