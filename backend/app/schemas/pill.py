"""알약 사진으로 약 찾기 (식약처 의약품 낱알식별 정보 + MedGemma 2 E4B 겉모습·각인) 요청·응답 모델."""

from pydantic import BaseModel, Field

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
    """사진 한 장의 생김새. 각인은 MedGemma 2 E4B가 따로 읽거나 사용자가 고친 것. 못 읽은 값은 빈 글."""

    imprint: str = Field("", max_length=40)  # 각인 글자
    shape: str = Field("", max_length=20)  # 모양 (식약처 DRUG_SHAPE와 같은 이름)
    color: str = Field("", max_length=20)  # 색 (식약처 COLOR_CLASS1과 같은 이름, 두 색이면 '하양, 노랑')
    line: str = Field("", max_length=20)  # 분할선: '없음'·'-'(한 줄)·'+'(십자)
    form: str = Field("", max_length=20)  # 제형: '정제'·'경질캡슐'·'연질캡슐'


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


class PillLookResponse(ApiResponse):
    """① 겉모습 (MedGemma 2 E4B). 각인 칸은 비어 있다."""

    front: PillLook
    back: PillLook | None = None  # 뒷면 사진을 올렸을 때만
    # 사진이 어두워 밝기를 올려 읽었는지 (앞면·뒷면 중 하나라도)
    brightened: bool = False


class PillImprintResponse(ApiResponse):
    """② 각인 (MedGemma 2 E4B). 못 읽었으면 빈 글 — 화면이 사용자에게 확인·입력을 받는다."""

    front: str = ""
    back: str | None = None  # 뒷면 사진을 올렸을 때만


class PillCandidatesRequest(BaseModel):
    """③ 약 찾기 (AI를 부르지 않음). 사용자가 고친 각인을 넣어 다시 부를 수 있다."""

    front: PillLook
    back: PillLook | None = None


class PillCandidatesResponse(ApiResponse):
    candidates: list[PillCandidate] = []
    # 각인 없이 모양·색으로만 찾았는지 (후보가 많고 정확도가 낮다)
    no_imprint: bool = False
    # 가장 잘 맞는 약도 60점 미만인지 (맞는 약을 못 찾았을 수 있음)
    low_score: bool = False
    # 낱알식별 데이터를 뒤에서 다시 받고 있는지 (마지막으로 받은 지 7일이 지남)
    refreshing: bool = False
    # 낱알식별 데이터가 아직 하나도 없는지 (처음 받는 중)
    empty_data: bool = False
