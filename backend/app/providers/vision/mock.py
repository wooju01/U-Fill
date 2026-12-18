"""알약 사진 읽기 mock: 사진과 상관없이 예시 알약(해열진통정 500mg (예시))의 앞면을 읽은 것처럼 돌려준다."""

from app.providers.vision.base import VisionProvider
from app.schemas.pill import PillLook


class MockVision(VisionProvider):
    def read_pill(self, image: bytes) -> PillLook:
        return PillLook(imprint="EX", shape="장방형", color="하양", line="-", form="정제")
