"""F01 개인 복약 정보. 저장소는 인자로 받아 FastAPI·DB와 분리한다."""

from datetime import datetime, timezone
from typing import Protocol

from app.core.exceptions import NotFoundError
from app.providers.public_data.base import PublicDataClient
from app.schemas.my_meds import MyMed, MyMedCreate, MyMedListResponse, MyMedResponse


class MyMedsStore(Protocol):
    """복약 목록 저장소 인터페이스. 지금은 메모리, 나중에 my_meds 테이블 구현을 붙인다."""

    def list(self, profile_id: str) -> list[MyMed]: ...
    def add(self, med: MyMed) -> MyMed: ...
    def next_id(self) -> int: ...


class InMemoryMyMedsStore:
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


def demo_seed(profile_id: str) -> list[MyMed]:
    """시연용 가짜 프로필의 기본 복약 목록."""
    now = datetime(2026, 1, 1, tzinfo=timezone.utc)
    return [
        MyMed(id=1, profile_id=profile_id, drug_id=1, drug_name="해열진통정 500mg (예시)",
              time_slots=["아침", "저녁"], memo="식후 복용", created_at=now),
        MyMed(id=2, profile_id=profile_id, drug_id=3, drug_name="항응고정 (예시)",
              time_slots=["아침"], memo=None, created_at=now),
    ]


def list_my_meds(store: MyMedsStore, profile_id: str) -> MyMedListResponse:
    return MyMedListResponse(profile_id=profile_id, items=store.list(profile_id))


def add_my_med(store: MyMedsStore, client: PublicDataClient, profile_id: str, data: MyMedCreate) -> MyMedResponse:
    drug = client.get_drug(data.drug_id)
    if drug is None:
        raise NotFoundError(f"약을 찾을 수 없습니다: {data.drug_id}")
    med = MyMed(
        id=store.next_id(),
        profile_id=profile_id,
        drug_id=drug.id,
        drug_name=drug.product_name,
        time_slots=data.time_slots,
        memo=data.memo,
        created_at=datetime.now(timezone.utc),
    )
    return MyMedResponse(item=store.add(med))
