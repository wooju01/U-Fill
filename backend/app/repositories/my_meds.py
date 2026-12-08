"""F01 복약 목록 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현 자리."""

from datetime import datetime, timezone
from typing import Protocol

from sqlalchemy.orm import Session

from app.core.exceptions import NotImplementedYetError
from app.schemas.my_meds import MyMed


class MyMedsRepository(Protocol):
    """복약 목록 저장소 인터페이스."""

    def list(self, profile_id: str) -> list[MyMed]: ...
    def add(self, med: MyMed) -> MyMed: ...
    def next_id(self) -> int: ...


class InMemoryMyMedsRepository:
    """mock 저장소. 서버를 재시작하면 초기화된다."""

    def __init__(self, seed: list[MyMed] | None = None) -> None:
        self._items: list[MyMed] = list(seed or [])

    def list(self, profile_id: str) -> list[MyMed]:
        return [m for m in self._items if m.profile_id == profile_id]

    def add(self, med: MyMed) -> MyMed:
        self._items.append(med)
        return med

    def next_id(self) -> int:
        return max((m.id for m in self._items), default=0) + 1


class SqlMyMedsRepository:
    """my_meds 테이블 저장소 자리."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def list(self, profile_id: str) -> list[MyMed]:
        # TODO: select(models.MyMed).where(profile_id == ...) + drugs 조인으로 drug_name 채우기
        raise NotImplementedYetError("my_meds DB 저장소는 아직 구현되지 않았습니다.")

    def add(self, med: MyMed) -> MyMed:
        raise NotImplementedYetError("my_meds DB 저장소는 아직 구현되지 않았습니다.")

    def next_id(self) -> int:
        raise NotImplementedYetError("my_meds DB 저장소는 아직 구현되지 않았습니다.")


def demo_seed(profile_id: str) -> list[MyMed]:
    """시연용 가짜 프로필의 기본 복약 목록."""
    now = datetime(2026, 1, 1, tzinfo=timezone.utc)
    return [
        MyMed(id=1, profile_id=profile_id, drug_id=1, drug_name="해열진통정 500mg (예시)",
              time_slots=["아침", "저녁"], memo="식후 복용", created_at=now),
        MyMed(id=2, profile_id=profile_id, drug_id=3, drug_name="항응고정 (예시)",
              time_slots=["아침"], memo=None, created_at=now),
    ]
