"""F05 약 봉투 사진 분석 모델."""

from typing import Literal

from pydantic import BaseModel, Field

from app.schemas.common import ApiResponse, ErrorResponse


class EnvelopeDrug(BaseModel):
    """봉투에서 읽은 약 하나. 읽지 못한 값은 비어 있다 (지어내지 않음)."""

    name: str | None = None  # 읽은 그대로 (OCR이 틀리게 읽었을 수 있음)
    amount: str | None = None  # 1회 양 ('1', '0.5')
    # 단위 ('정', '캡슐', '포', 'mL', '매'). 정·캡슐은 이름의 제형, 물약·가루약은 봉투에 또렷이 읽힌 글자 먼저. 모르면 비움
    unit: str | None = None
    times_per_day: int | None = None
    days: int | None = None
    timing: str | None = None  # 복용 시간 ('식후 30분'). 봉투에 문장으로 적혀 있을 때만
    # 읽은 이름(괄호·띄어쓰기 빼고)이 우리 약 데이터의 제품명과 똑같으면 True
    verified: bool = False
    # 이름에 흐린 글자(확신 점수 0.6 미만)가 있어 이름을 지웠으면 True ('글자가 흐려서 읽을 수 없어요')
    unclear: bool = False
    # unclear일 때 비교용으로 보여 줄 사진에서 읽힌 글자. 흐린 글자는 '?' ('세토?이?서방정')
    read_text: str | None = None
    # 봉투에 이름이 '...'으로 잘려 인쇄돼 있으면 True ('이름이 잘려 있어요'). name은 잘린 앞부분
    truncated: bool = False
    # 또렷하게 읽었지만 약 데이터(DB·공공 API)에 똑같은 약도 비슷한 약도 없으면 True ('약 데이터에서 찾지 못했어요')
    not_found: bool = False
    # 식약처 허가가 끝난 약이면 그 상태('취하'·'취소'·'유효기간만료')와 날짜('YYYYMMDD') (사용자 결정, 실측: 알비스정 취하 2024-02-07)
    cancelled: str | None = None
    cancelled_date: str | None = None
    # 약 데이터에 없는데 식약처가 제때 답하지 않아 확인하지 못했으면 True ('식약처에서 확인하지 못했어요', 사용자 결정)
    lookup_failed: bool = False
    # 흐린 글자가 있어 지운 복용방법 값 ('amount', 'times_per_day', 'days') — 화면에 그 값만 '읽지 못했어요'
    unclear_fields: list[str] = []
    # 똑같은 약이 없을 때 비슷한 제품명 (최대 3개, '혹시 이 약인가요?'). 이름을 바꾸지 않고 사용자가 고른다
    suggestions: list[str] = []
    # 1회 양은 있는데 단위를 모를 때, 제안 이름마다 그 이름의 제형으로 정한 단위 ({'세브론캡슐': '캡슐'}).
    # 사용자가 제안을 고르면 화면이 이 단위로 채우고, 선택을 취소하면 다시 비운다 (사용자 결정)
    suggestion_units: dict[str, str] = {}


class OcrEnvelopeResponse(ApiResponse):
    job_id: str
    status: Literal["done", "failed"]
    # 원본 사진은 저장하지 않고, 추출한 약 이름만 돌려준다
    extracted_names: list[str]
    # 약 이름과 복용방법
    drugs: list[EnvelopeDrug] = []
    # 읽은 글자 전체 (표 제목 줄부터, 개인정보 줄은 뺌). 저장하지 않는다
    lines: list[str] = []
    # lines의 줄마다 흐린 글자(확신 점수 0.6 미만)의 글자 위치. 점수를 못 주는 OCR이면 모두 빈 목록
    line_marks: list[list[int]] = []
    # 사진에서 읽은 조제일자 ('YYYYMMDD'). 못 읽었으면 없음 — 그때는 저장한 날을 쓴다 (사용자 결정)
    dispense_date: str | None = None


class EnvelopeNameCheckRequest(BaseModel):
    """분석 결과에서 사용자가 직접 고친 약 이름 (사용자 결정: 고친 이름으로 약 데이터를 다시 찾음)."""

    name: str = Field(min_length=1, max_length=100)


class EnvelopeNameCheckResponse(ApiResponse):
    """고친 이름을 사진 분석과 같은 기준으로 찾은 결과.

    똑같은 약이 있으면 verified, 비슷한 약만 있으면 suggestions(최대 3개), 아무것도 없으면 not_found.
    """

    name: str
    verified: bool = False
    suggestions: list[str] = []
    # 제안 이름마다 그 이름의 제형으로 정한 단위 ({'세브론캡슐': '캡슐'}). 고친 칸에 단위가 없을 때 화면이 씀
    suggestion_units: dict[str, str] = {}
    not_found: bool = False
    # 허가가 끝난 약·식약처 확인 실패 (EnvelopeDrug와 같은 뜻)
    cancelled: str | None = None
    cancelled_date: str | None = None
    lookup_failed: bool = False


class OcrEnvelopeEvent(BaseModel):
    """진행 상황 스트림(NDJSON)의 한 줄 (사용자 결정: 분석 진행 상황 표시).

    - step: 단계가 바뀜 (prepare 사진 준비 → read 글자 읽기 → match 약 데이터 찾기 → (reread 못 찾은 약이 있으면 크게 다시 읽기) → finish 정리)
    - lines: 지금까지 읽은 줄 수 (count). 읽은 글자 내용은 보내지 않는다 — 다 읽기 전에는 개인정보 줄을 가릴 수 없어서
    - search: 지금 식약처에서 찾는 약 이름들(names)과 읽은 약의 수(count). reread 단계에서는 크게 다시 읽는 약.
      흐린 글자는 '?'로 가린다 (사용자 결정: 찾는 약 이름을 보여 줌)
    - done: 마지막 줄, 결과(result)
    - error: 마지막 줄, 표준 오류(error)
    """

    type: Literal["step", "lines", "search", "done", "error"]
    step: Literal["prepare", "read", "match", "reread", "finish"] | None = None
    count: int | None = None
    names: list[str] | None = None
    result: OcrEnvelopeResponse | None = None
    error: ErrorResponse | None = None
