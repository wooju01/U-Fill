"""알약 사진 읽기 mock: 사진과 상관없이 예시 알약(해열진통정 500mg (예시))의 앞면을 읽은 것처럼 돌려준다."""

from app.providers.vision.base import VisionProvider
from app.schemas.pill import PillLook


class MockVision(VisionProvider):
    def read_look(self, image: bytes) -> tuple[PillLook, bool]:
        return PillLook(shape="장방형", color="하양", line="-", form="정제"), False

    def read_imprint(self, image: bytes, turned: bool = False) -> str:
        return "EX"
