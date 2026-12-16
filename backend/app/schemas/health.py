from typing import Literal

from app.schemas.common import ApiResponse


class HealthResponse(ApiResponse):
    api: Literal["up"] = "up"
    db: Literal["up", "down"]
    # 지금 mock(예시 데이터)으로 도는 부분 (llm·embedding·drug_db·web·ocr·pharmacy). 비면 모두 실제
    mock_parts: list[str] = []
