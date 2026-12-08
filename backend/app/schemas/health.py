from typing import Literal

from app.schemas.common import ApiResponse


class HealthResponse(ApiResponse):
    api: Literal["up"] = "up"
    db: Literal["up", "down"]
    use_mock: bool
