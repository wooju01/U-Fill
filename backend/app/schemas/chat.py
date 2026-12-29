"""F07 AI 채팅 모델.

HTTP 채팅(/chat, /chat/stream)은 화면이 대화 기록을 매번 보내고, WebSocket 채팅(/chat/ws)은 서버가 대화방(DB)에서 읽는다.
"""

from typing import Annotated, Any, Literal

from pydantic import BaseModel, Field, field_validator

from app.schemas.common import ApiResponse, ErrorResponse
from app.schemas.drugs import DrugKind, SectionType

# 한 질문에 함께 물을 수 있는 약 이름 수 (사진에서 고른 약). 약 봉투·처방전 여러 장이면 10개를 넘기도 한다.
# 화면 frontend/src/constants/chat.js의 MAX_DRUG_NAMES와 같이 바꾼다
MAX_DRUG_NAMES = 20


class ChatMessage(BaseModel):
    role: Literal["user", "assistant"]
    content: str = Field(min_length=1, max_length=2000)


class ChatRequest(BaseModel):
    # 지난 대화 + 이번 질문 (마지막은 반드시 user)
    messages: list[ChatMessage] = Field(min_length=1, max_length=20)
    # 이번 질문의 약 이름들 (사진에서 사용자가 확인한 이름). 2개 이상이면 약마다 따로 찾는다
    drug_names: list[Annotated[str, Field(min_length=1, max_length=60)]] = Field(default_factory=list, max_length=MAX_DRUG_NAMES)
    # 답할 채팅 모델 (GET /chat/models의 id). 비우면 서버 기본값(models.jsonc). 질문 세트(scripts/chat_eval.py --model)가 씀
    model: str | None = Field(default=None, min_length=1, max_length=60)

    @field_validator("messages")
    @classmethod
    def last_is_user(cls, v: list[ChatMessage]) -> list[ChatMessage]:
        if v[-1].role != "user":
            raise ValueError("마지막 메시지는 사용자 질문이어야 합니다.")
        return v


class ChatAsk(BaseModel):
    """WebSocket 질문 (type: ask). 대화 기록은 보내지 않는다 — 서버가 대화방(DB)에서 읽는다.

    conversation_id가 없으면 새 대화방을 만든다.
    """

    conversation_id: int | None = None
    content: str = Field(min_length=1, max_length=2000)
    drug_names: list[Annotated[str, Field(min_length=1, max_length=60)]] = Field(default_factory=list, max_length=MAX_DRUG_NAMES)
    # 답할 채팅 모델 (GET /chat/models의 id). 비우면 서버 기본값(models.jsonc)
    model: str | None = Field(default=None, min_length=1, max_length=60)


class ChatResume(BaseModel):
    """WebSocket 이어받기 (type: resume). 답(assistant) 번호와, 이미 받은 진행 상황 개수(from_seq)."""

    message_id: int
    from_seq: int = Field(default=0, ge=0)


class ChatSource(BaseModel):
    """답변 근거로 쓴 약 정보."""

    drug_id: int
    kind: DrugKind
    product_name: str
    section_type: SectionType
    source: str


class LabelSource(BaseModel):
    """답변 근거로 쓴 식약처 약 설명서 (e약은요·허가정보)."""

    product_name: str
    section_type: str
    source: str
    url: str
    # 답의 근거가 된 설명서 원문 문장 (증상으로 약 찾기: 효능 첫 문장·음주 주의 문장). 없으면 항목 이름만 보여 준다
    quote: str | None = None


class WebSource(BaseModel):
    """답변 근거로 쓴 웹 검색 결과 (확인되지 않은 정보)."""

    title: str
    url: str


class RecordSource(BaseModel):
    """답변 근거로 쓴 내 정보 기록 (내 약·진찰). 목록이 어디서 왔는지 보여 주는 카드 한 장 (2026-12-17)."""

    title: str
    detail: str


class ChatLink(BaseModel):
    """답 아래에 붙는 화면 이동 버튼. page는 화면 이름(경로는 프론트 constants/routes.js가 정함)."""

    label: str
    page: Literal["medications", "medications_import"]


class ChatPlaceMap(BaseModel):
    """답 아래에 붙는 약국·병원 지도. 좌표는 넣지 않는다 — 대화 기록에 사용자의 위치가 남지 않게 화면이 그때 찾는다."""

    place: str = ""  # 찾을 장소 이름, 비면 내 위치
    kinds: list[Literal["pharmacy", "hospital"]]


class NameSuggestion(BaseModel):
    """약 이름 제안: 질문 속 original을 name으로 바꿔 다시 물어볼 수 있다 (오타 대응)."""

    original: str
    name: str


class AgentStep(BaseModel):
    """에이전트가 한 단계에서 생각하고 부른 도구 (화면 표시용)."""

    thought: str
    tool: str  # 화면에 보여 줄 도구 이름
    query: str
    found: bool  # 도구가 결과를 찾았는지
    by_rule: bool = False  # AI 대신 규칙이 정한 단계인지 (AI 형식 오류·결과 없이 멈춤 등)
    failed: bool = False  # 오류로 호출이 끝나지 못함 (found=False와 구분: 그건 호출은 됐는데 결과 없음)
    anchor: str | None = None  # 답에서 이 단계가 속한 약 머리줄 이름 (여러 약 답의 위치 고정용, AI 검색어와 다를 수 있음)


class ChatBlock(BaseModel):
    """답을 이루는 블록 하나 (순서대로 붙여서 보여 준다, 매칭 없음).

    tool: 그 자리에서 부른 도구 호출, answer: 그 자리에서 쓴 답 토막,
    reasoning: 답을 쓰기 전 AI의 생각 (모델 원문 그대로, 영어일 수 있음 — 안전 검사 전이라 화면은 접어서 보여 준다).
    같은 답의 블록은 같은 chat_id를 갖고 seq 1, 2, 3... 순서대로 붙인다.
    """

    kind: Literal["tool", "answer", "reasoning"]
    chat_id: str = ""  # 이 답의 조립 키 (uuidv7 32자리 hex)
    seq: int = 0  # 답 안의 순서 (1부터)
    step: AgentStep | None = None  # tool 블록의 도구 호출
    text: str = ""  # answer 블록의 답 글자, reasoning 블록의 생각 글
    seconds: float | None = None  # reasoning 블록: 생각한 시간(초)


class ChatResponse(ApiResponse):
    reply: str
    # 답 블록 조립 순서 (tool 호출과 답 토막이 나온 순서 그대로). 없으면 예전처럼 reply + steps로 보여 준다
    blocks: list[ChatBlock] = []
    # 이 답의 조립 키 (uuidv7 32자리 hex, blocks의 chat_id와 같음)
    chat_id: str = ""
    sources: list[ChatSource]
    # 우리 약 데이터에 근거가 없어 식약처 약 설명서로 답했을 때만 채워진다
    label_sources: list[LabelSource] = []
    # 우리 데이터·식약처 모두 없어 백과사전으로 보충했을 때만 채워진다
    web_sources: list[WebSource] = []
    # 내 약·내 기록 도구로 답했을 때 (내 정보 기록에서 가져온 목록)
    record_sources: list[RecordSource] = []
    # 에이전트가 이번 답변에 쓴 도구 이름 (화면 표시용)
    tools_used: list[str] = []
    # 에이전트가 단계마다 생각한 것과 부른 도구
    steps: list[AgentStep] = []
    # 아무 자료도 못 찾았을 때, 오타로 보이는 약 이름의 비슷한 실제 이름 ("혹시 이 약인가요?")
    suggestions: list[NameSuggestion] = []
    # 답 아래 화면 이동 버튼 (진료정보 넣기 요청 → 내 정보·가져오기 화면)
    links: list[ChatLink] = []
    # 약국·병원을 찾는 질문이면 답 아래에 보여 줄 지도
    place_map: ChatPlaceMap | None = None
    # true면 규칙이 응급 표현을 감지해 AI 대신 고정 안내를 돌려준 것
    emergency: bool


class ChatEvent(BaseModel):
    """POST /api/v1/chat/stream이 한 줄씩 보내는 진행 상황 (NDJSON).

    status·thinking·answering: 지금 하는 일 / tool: 도구를 부르기 시작 / tool_done: 도구 결과
    thought: 계획 중인 AI의 생각(받은 데까지의 전체 글, text) / delta: 답변 문장 하나 (검사를 통과한 것만, text) /
    reasoning: 답을 쓰기 전 AI의 생각 조각 (모델 원문, 이어 붙인다, text) /
    done: 최종 답변(response, 마지막 줄) / error: 처리 중 오류(error, 마지막 줄, 표준 오류 형식)
    """

    type: Literal["status", "thinking", "thought", "reasoning", "tool", "tool_done", "answering", "delta", "done", "error"]
    # 화면에 보여 줄 짧은 설명
    message: str = ""
    step: AgentStep | None = None
    # delta: 이어 붙일 답변 문장
    text: str | None = None
    response: ChatResponse | None = None
    error: ErrorResponse | None = None


class PhotoDrug(BaseModel):
    """사진에서 찾은 약 이름 하나. confirmed면 실제 약 이름과 맞춰 본 것, 아니면 사용자가 확인해야 한다."""

    text: str  # 사진에서 읽은 글자 (OCR 결과)
    confirmed: bool
    name: str | None = None  # 확인된 제품명 (우리 약 정보·식약처)
    ask_name: str | None = None  # 질문에 넣을 이름 (괄호 속 성분명 등을 뺀 것)
    source: str | None = None  # 확인한 자료
    suggestion: str | None = None  # 확인 못 했을 때 '혹시 이 약?' 후보 (suggestions의 첫째)
    # '혹시 이 약인가요?' 후보 (최대 3개, 약 봉투 분석 F05와 같은 제안)
    suggestions: list[str] = []
    # 이름에 흐린 글자가 있어 읽을 수 없음 (text는 흐린 글자를 '?'로 바꾼 글자)
    unclear: bool = False
    truncated: bool = False  # 봉투에 이름이 잘려 인쇄됨 ('이름이 잘려 있어요')
    not_found: bool = False  # 약 데이터·공공 API에 없음 ('약 데이터에서 찾지 못했어요.')
    cancelled: str | None = None  # 식약처 허가가 끝난 약의 상태 ('취하' 등)와 날짜 ('YYYYMMDD'). 확인됨으로 보지 않는다
    cancelled_date: str | None = None
    lookup_failed: bool = False  # 식약처가 제때 답하지 않아 확인하지 못함
    # 복용방법 (약 봉투 분석 F05에서 읽은 그대로, 읽지 못한 값은 비어 있음). 카드에 '1회 1정 · 하루 3번 · 7일 · 식후 30분'
    amount: str | None = None
    unit: str | None = None
    times_per_day: int | None = None
    days: int | None = None
    timing: str | None = None
    unclear_fields: list[str] = []  # 흐린 글자라 지운 복용방법 값 ('amount' 등) — 그 값만 '읽지 못했어요'
    suggestion_units: dict[str, str] = {}  # 단위를 모를 때 제안 이름마다 그 제형 단위


class ChatPhotoResponse(ApiResponse):
    """채팅 사진 첨부: 사진에서 찾은 약 이름들. 사진과 OCR 원문은 저장하지 않는다."""

    drugs: list[PhotoDrug]
    # 사진에서 읽은 조제일자 ('YYYYMMDD', 약 봉투 분석 F05). 못 읽었으면 없음 — '내 정보에 추가'는 오늘 날짜를 묻는다
    dispense_date: str | None = None
    # 카드를 남긴 대화 기록 (대화방이 없었으면 새로 만든 대화방, 카드 메시지 번호 — '질문함'·'추가함'을 남길 때 씀)
    conversation_id: int | None = None
    message_id: int | None = None


class EnvelopeRecordDrug(BaseModel):
    """채팅의 약 봉투 모달에서 찾은 약 하나 (모달이 고른 이름·고친 복용방법을 덮어쓴 값). 약 데이터에서 확인된 약만."""

    name: str = Field(..., min_length=1, max_length=200)
    amount: str | None = Field(None, max_length=20)
    unit: str | None = Field(None, max_length=20)
    times_per_day: int | None = Field(None, ge=1, le=24)
    days: int | None = Field(None, ge=1, le=3650)
    timing: str | None = Field(None, max_length=50)
    # 알약 모달(2026-12-29)에서 고른 후보의 식약처 각인 (앞/뒤). 약 봉투는 비움
    imprint: str | None = Field(None, max_length=80)


class EnvelopeRecordCard(BaseModel):
    """모달의 분석 결과 중 채팅 말풍선에 남길 요점 (사용자 결정 (다), 2026-12-28): 찾은 약 목록·조제일자.

    kind: 'envelope'(약 봉투·처방전) / 'pill'(알약 사진, 2026-12-29 — 후보 중 사용자가 고른 약 하나만).
    """

    kind: Literal["envelope", "pill"] = "envelope"
    drugs: list[EnvelopeRecordDrug] = Field(..., min_length=1, max_length=30)
    dispense_date: str | None = Field(None, pattern=r"^\d{8}$")


class EnvelopeRecorded(ApiResponse):
    """모달의 분석 결과를 남긴 대화방·카드 메시지 번호 (대화방이 없었으면 새로 만듦)."""

    conversation_id: int
    message_id: int


class PhotoCardMark(BaseModel):
    """사진 카드에서 한 일: 고른 약으로 질문함(used)·내 정보에 추가함(added). 보낸 것만 바꾼다."""

    used: bool | None = None
    added: bool | None = None


class PhotoCardMarked(ApiResponse):
    card: dict[str, Any]


class ChatModelOption(BaseModel):
    """채팅에서 고를 수 있는 모델 (프롬프트가 등록된 = 팀이 시험한 모델)."""

    id: str
    label: str
    # llama 서버 설정(scripts/llm-models.ini)에 있는지. 없으면 고를 수 없다
    available: bool


class ChatModels(ApiResponse):
    models: list[ChatModelOption]
    default: str
