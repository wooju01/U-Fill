"""알약 사진으로 약 찾기 (식약처 의약품 낱알식별 정보 + Qwen2.5-VL) 요청·응답 모델."""

from pydantic import BaseModel

from app.schemas.common import ApiResponse


class PillIdentity(BaseModel):
    """낱알식별 정보 한 건 (식약처 MdcinGrnIdntfcInfoService03 응답 그대로의 값). 품목일련번호(ITEM_SEQ)로 겹치지 않게 저장한다."""

    item_seq: str
    item_name: str
    entp_name: str = ""
    print_front: str = ""  # 앞면 각인 (PRINT_FRONT)
    print_back: str = ""  # 뒷면 각인 (PRINT_BACK)
    drug_shape: str = ""  # 모양 (DRUG_SHAPE, 예: 원형·타원형·장방형)
    color_front: str = ""  # 색 (COLOR_CLASS1, 예: 하양·노랑)
    color_back: str = ""  # 뒷면 색 (COLOR_CLASS2, 앞뒤 색이 다른 캡슐 등)
    line_front: str = ""  # 앞면 분할선 (LINE_FRONT)
    line_back: str = ""  # 뒷면 분할선 (LINE_BACK)
    form_name: str = ""  # 제형 (FORM_CODE_NAME, 예: 필름코팅정·경질캡슐)
    chart: str = ""  # 생김새 설명 (CHART)
    image_url: str = ""  # 식약처 알약 사진 (ITEM_IMAGE)
    etc_otc: str = ""  # 전문/일반의약품
    class_name: str = ""  # 약효 분류
    change_date: str = ""  # 식약처 변경일 (CHANGE_DATE)


class PillLook(BaseModel):
    """사진 한 장에서 읽은 생김새 (Qwen2.5-VL). 못 읽은 값은 빈 글."""

    imprint: str = ""  # 각인 글자
    shape: str = ""  # 모양 (식약처 DRUG_SHAPE와 같은 이름)
    color: str = ""  # 색 (식약처 COLOR_CLASS1과 같은 이름)
    line: str = ""  # 분할선: '없음'·'-'(한 줄)·'+'(십자)
    form: str = ""  # 제형: '정제'·'경질캡슐'·'연질캡슐'


class PillCandidate(BaseModel):
    """일치도 순서로 보여 줄 약 후보."""

    item_seq: str
    item_name: str
    entp_name: str = ""
    image_url: str = ""
    chart: str = ""
    print_front: str = ""
    print_back: str = ""
    drug_shape: str = ""
    color_front: str = ""
    color_back: str = ""
    form_name: str = ""
    score: int  # 일치도 0~100
    matched: list[str] = []  # 맞은 칸 이름 (각인·모양·색·분할선·제형)
    different: list[str] = []  # 다른 칸 이름


class PillIdentifyResponse(ApiResponse):
    front: PillLook  # 앞면 사진에서 읽은 것
    back: PillLook | None = None  # 뒷면 사진에서 읽은 것 (뒷면을 올렸을 때만)
    candidates: list[PillCandidate] = []
    # 각인을 못 읽어 모양·색으로만 찾았는지 (후보가 많고 정확도가 낮다)
    no_imprint: bool = False
    # 낱알식별 데이터를 뒤에서 다시 받고 있는지 (일치도가 낮고 마지막으로 받은 지 7일이 지남)
    refreshing: bool = False
    # 낱알식별 데이터가 아직 하나도 없는지 (처음 받는 중)
    empty_data: bool = False
