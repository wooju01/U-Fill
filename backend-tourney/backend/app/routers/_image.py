"""사진 업로드 공통 검사 (F05 약 봉투 분석, F07 채팅 사진 첨부). 사진은 저장하지 않는다."""

from fastapi import UploadFile

from app.core.exceptions import AppError

MAX_IMAGE_BYTES = 10 * 1024 * 1024  # 10MB


def check_image(image: UploadFile, data: bytes) -> bytes:
    """이미지 파일인지, 10MB 이하인지 확인한다. data는 MAX_IMAGE_BYTES + 1까지 읽은 내용."""
    if not (image.content_type or "").startswith("image/"):
        raise AppError("INVALID_FILE", "이미지 파일만 올릴 수 있습니다.", 400, {"content_type": image.content_type})
    if len(data) > MAX_IMAGE_BYTES:
        raise AppError("PAYLOAD_TOO_LARGE", "이미지는 10MB 이하만 올릴 수 있습니다.", 413)
    return data
