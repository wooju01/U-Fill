"""도구가 받는 것(ToolContext)과 돌려주는 것(ToolResult), 도구 이름 상수."""

import re
import threading
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field

from app.providers.drug_label.base import DrugLabel, DrugLabelProvider
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.rerank.base import Reranker
from app.providers.web_search.base import WebSearchProvider
from app.providers.web_search.text import keywords, raw_word
from app.rag.retriever import Retriever
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.date_memos import DateMemosRepository
from app.repositories.drugs import DrugsRepository, compact_name, has_inserted_letters
from app.repositories.medications import MedicationsRepository
from app.rules.chat_guard import ANIMAL_WORDS
from app.schemas.chat import ChatSource, LabelSource, RecordSource, WebSource

# 채팅 기본 방식 (2026-12-21 실험에서 정식으로, 처음은 브랜치 experiment/loosen-code-rules) AI가 판단하고 코드는 돕는다:
# 도구 고르기 안전망은 'AI 형식 오류'와 '같은 검색·확인 반복'만 남기고, 나머지는 AI가 고른 대로 따른다.
# 도구는 물은 항목을 고르지 않고 기본 항목을 모두 넘기고, 목록으로 쓸지·글로 쓸지도 AI가 정한다.
# 항목별 정리(코드가 칸을 맞춤)·자료 없는 항목 고정 답·심한 부작용 원문·병용 분류 안전망·목록 밖 약 빼기·
# 근거 없는 나열 빼기·지어낸 대화 자르기·흐릿한 증상 되묻기·※ 고정 안내도 쓰지 않는다. False면 예전 규칙 모드(되돌리기용)
LOOSE_RULES = True


def loose_rules() -> bool:
    """실험 스위치를 부를 때마다 읽는다 (테스트는 conftest가 False로 바꿔 예전 규칙을 확인한다)."""
    return LOOSE_RULES

@dataclass(frozen=True)
class ToolContext:
    """도구 실행에 필요한 것. 질문 벡터는 미리 한 번만 만든다 (모델 교체 줄이기)."""

    retriever: Retriever
    web: WebSearchProvider
    label: DrugLabelProvider
    # mock 예시 DUR 규칙. 약 데이터가 mock일 때만 있고, 실제 DB면 None (실제 병용금기는 combo_taboos)
    client: PublicDataClient | None
    my_meds: MedicationsRepository
    # 로그인한 사용자 id. 비어 있으면 로그인하지 않음 → 내 약 목록 없음
    user_id: str
    # 이번 도구 호출의 검색어 (AI가 고른 약 이름, 없으면 최근 질문들)
    search_text: str
    query_vector: list[float]
    # 최근 사용자 질문들 그대로 — 무엇을 물었는지(부작용·내 약 등) 판단할 때 쓴다
    question: str = ""
    # 마지막 질문 하나 — 약 설명서에서 어느 항목(효능·부작용 등)을 넘길지 정할 때 쓴다
    # (최근 질문을 합치면 앞 질문 '탁센 뭐야?'의 '뭐야' 때문에 다음 약도 효능만 넘어간다 — 실측)
    last_question: str = ""
    top_k: int = 3
    web_max_results: int = 3
    # 우리 약 데이터의 약 상세 (retriever와 같은 곳: MOCK_DRUG_DB=false면 DB). 비우면 client를 쓴다 (mock은 둘이 같음)
    drugs: DrugsRepository | None = None
    # 식약처에서 찾은 설명서를 모아 둔다 (자르기 전 원문). 라우터가 응답 뒤에 우리 약 데이터에 저장한다.
    # 여러 약을 동시에 찾을 때도 같은 목록을 함께 쓴다 (append만 하므로 스레드끼리 섞여도 된다)
    found_labels: list[DrugLabel] = field(default_factory=list)
    # 질문한 이름과 비슷하지만 그 약이라고 단정할 수 없는 약: (질문 낱말, 제품명). 답하지 않고 '혹시 이 약?'으로만 묻는다
    unsure: list[tuple[str, str]] = field(default_factory=list)
    # 실제 DUR 병용금기 조회 (약 번호, 품목기준코드) → (상대 성분별 묶음, 전체 건수, 일부만인지).
    # 상세 화면과 같은 함수: DB에 저장된 게 있으면 DB, 없으면 DUR API를 불러 저장한다. 비우면 mock 규칙만 쓴다
    combo_taboos: Callable[[int, str], tuple[list[dict], int, bool]] | None = None
    # 내 정보의 진찰기록·일자메모 (날짜별 내 기록 조회용). 없으면 약 목록만 쓴다
    care_visits: CareVisitsRepository | None = None
    date_memos: DateMemosRepository | None = None
    # 우리 DB를 쓰는 도구는 이 잠금 안에서 하나씩 돈다 (run_tool). 저장소·검색기가 요청 하나의 DB 세션을 같이 쓰는데,
    # 여러 약을 동시에 찾을 때 세션을 여러 스레드가 함께 쓰면 안 된다. replace()로 만든 약별 ctx도 같은 잠금을 쓴다
    db_lock: threading.Lock = field(default_factory=threading.Lock)
    # 증상으로 약 찾기의 C 방식(AI가 질문 정리 → 우리 DB 그 항목에서 찾기 → 리랭커). 하나라도 없으면 예전 방식(e약은요)만
    llm: LLMProvider | None = None
    embedder: EmbeddingProvider | None = None
    reranker: Reranker | None = None
    # 식약처에서 받은 성분을 품목기준코드로 DB에 저장 (따로 연 DB 세션 — 답이 끝난 뒤 늦게 온 조회도 저장할 수 있게).
    # 비우면(mock DB·테스트) 늦은 조회는 버린다
    save_ingredients: Callable[[str, list[str]], None] | None = None
    # C 방식 질문 정리 결과를 한 질문 안에서 다시 쓰려고 담아 둔다 (계획 앞에서 한 번 정리하면 도구가 다시 묻지 않음)
    question_plan: dict = field(default_factory=dict)
    # (2026-12-24) 이번 질문에 '내 약·내 기록'이 보여 준 약: {"items": [(이름, 우리 약 번호 또는 None), …]}. 비어 있으면 내 약 도구를 부르지 않음.
    # 있으면 증상 도구는 우리 약 데이터 전체가 아니라 이 약들의 설명서에서만 찾는다 ('내가 먹는 약 중 졸린 거 있어?').
    # 단계마다 ctx를 복사(replace)해도 이어지도록 question_plan처럼 같은 dict를 함께 쓴다
    my_drugs: dict = field(default_factory=dict)

    @property
    def drug_repo(self) -> DrugsRepository:
        return self.drugs or self.client

    @property
    def asked(self) -> str:
        return self.question or self.search_text


@dataclass
class ToolResult:
    # AI에게 넘길 도구 결과 글. 비어 있으면 근거 없음
    observation: str
    sources: list[ChatSource] = field(default_factory=list)
    label_sources: list[LabelSource] = field(default_factory=list)
    web_sources: list[WebSource] = field(default_factory=list)
    record_sources: list[RecordSource] = field(default_factory=list)
    # 찾은 약이 전문의약품인지 (식약처 허가정보) — 답변에서 '복용을 중단하세요'를 바꾸는 데 쓴다
    prescription: bool = False
    # 병용 규칙이 찾은 경고: ((약마다 이름 후보들), 사용자에게 보여 줄 경고 문장). AI가 빠뜨려도 답에 넣는다
    warnings: list[tuple[tuple[tuple[str, ...], ...], str]] = field(default_factory=list)
    # 증상으로 약 찾기: 답 아래에 규칙이 붙일 근거(효능 원문 목록)와 찾은 약 이름 (AI 답에서 목록 밖의 약을 거른다)
    appendix: str = ""
    drug_names: tuple[str, ...] | None = None
    # 내 약·내 기록: 답 아래에 붙인 약 목록(appendix)의 약 이름. AI가 같은 목록을 또 옮겨 적은 문장은 보내지 않는다
    record_names: tuple[str, ...] = ()
    # 증상 도구가 효능이 아닌 항목(부작용·주의사항·상호작용) 글에서 찾았으면 그 항목 이름 — 답 지시를 그 항목 전용으로 바꾼다
    symptom_section: str = ""
    # 증상(효능) 질문의 약별 카드 ((약 이름, 카드 글), …) — 답을 약마다 따로 쓸 때 그 약 카드만 AI에게 준다 (2026-12-24)
    symptom_cards: tuple[tuple[str, str], ...] = ()
    # 약 종류의 부작용을 물었을 때('감기약 부작용이 뭐야') 그 약 종류 낱말 — 약마다 쓰는 답 지시에 '증상이 아니라 부작용 질문'을 붙인다
    symptom_focus: str = ""

    # 허가가 끝난 약 안내 문장 (규칙이 답 맨 앞에 붙인다. AI에게는 넘기지 않는다)
    notices: tuple[str, ...] = ()
    # 식약처가 제때 답하지 않아 없는 약인지 알 수 없음
    lookup_failed: bool = False

    @property
    def from_web(self) -> bool:
        return bool(self.web_sources)


# 동물을 말했을 때만 동물용 약을 찾는다 (DB에 동물용 약이 8천여 건이라 사람 약 질문에 섞이지 않게)
_ANIMAL_WORDS = ANIMAL_WORDS  # rules/chat_guard와 같은 목록 (수의사 문구 바꾸기에도 씀)


# 이름 뒤에 이것만 붙으면 같은 약으로 본다: 염·수화물 표기 + 방출·코팅 표기 + 제형 ('타이레놀' → 타이레놀정, '탁센' → 탁센연질캡슐)
_SAME_REST = re.compile(
    r"(?:[가-힣]{1,5}산염|염산염|나트륨|칼륨|칼슘|마그네슘|[가-힣]?수화물|무수물)*"
    r"(?:연질|경질|장용|서방|속방|지속|구강붕해|구강|속붕|츄어블|필름코팅|코팅|건조|현탁|내복|외용|점안|점비|주사|"
    r"이알|에스알|씨알|엑스알|엑스엘|오디티|오디|er|sr|cr|xr|xl|odt|od)*"
    r"(?:정제|정|캡슐제|캡슐|캅셀|시럽|세립|과립|산|액|현탁액|연고|크림|겔|로션|패치|패취|플라스타|플라스터|주|필름|츄정|환)?"
)
_FORM_END = re.compile(r"(?:정|캡슐|시럽|과립|액)(?=\d|$)")


def _squeeze(name: str) -> str:
    return re.sub(r"[\s\-·]+", "", name).lower()


# 질문에서 약 이름 후보로 볼 낱말 수 (keywords는 뒤쪽 낱말부터 센다). 5개로 자르면 긴 질문 맨 앞의 약 이름이 빠졌음
# (2026-12-29 실측: '지르텍 먹고 나서 자꾸 하품이 나와, 원래 그래?'의 '지르텍', a30-27의 '와파린' — 약 이름이 없는 질문으로 봄).
# 채팅 질문은 낱말이 대부분 10개 안팎이라 사실상 다 본다. 30은 긴 글을 붙여 넣었을 때 DB 검색이 끝없이 늘지 않게 하는 상한.
# 엉뚱한 약이 잡히는 것은 자르기가 아니라 뒤의 이름 판정(_mentions·is_other_drug·has_our_drug)이 막는다
NAME_WORDS = 30


def unsure_word(ctx: ToolContext, product: str, ingredients: Sequence[str] = ()) -> str | None:
    """질문에 적은 이름과 비슷하지만 그 약이라고 단정할 수 없는 제품이면 그 질문 낱말. 질문한 약이 맞으면 None.

    '알비스'·'알비스정'이라고 물었을 때 '알비스톨정'은 이름에 다른 글자가 더 있는 다른 약이다 (사용자 결정: 확정해서 답하지 않는다).
    질문 낱말 뒤에 제형·함량·염만 붙었거나, 성분 이름으로 물었으면 질문한 약으로 본다. AI가 적은 검색어는 믿지 않고 질문만 본다.
    """
    texts = (getattr(ctx, "last_question", ""), ctx.asked)
    words = list(dict.fromkeys(w for t in texts for w in keywords(t, limit=NAME_WORDS) if len(w) >= 2))
    # 조사처럼 보여 떼인 끝 글자도 본다 ('판콜에이가' → '판콜에')
    raws = list(dict.fromkeys(_squeeze(x) for t in texts for w in words for x in (w, raw_word(t, w))))
    name = _squeeze(compact_name(product))
    inner = _squeeze(" ".join([*re.findall(r"\(([^)]*)\)", product), *ingredients]))
    if any(w in inner for w in raws):
        return None
    unsure = None
    for word in words:
        w = _squeeze(word)
        for raw in dict.fromkeys(r[:n] for r in (w, *raws) if r.startswith(w) for n in range(len(w), len(r) + 1)):
            at = name.find(raw)
            if at < 0:
                continue
            rest = name[at + len(raw) :]
            # '타이레놀 콜드에스'처럼 나눠 적은 나머지 낱말은 질문에 있는 말이다
            for other in raws:
                if not other.startswith(w):
                    rest = rest.replace(other, "")
            if _SAME_REST.fullmatch(re.split(r"\d", rest, maxsplit=1)[0]):
                return None
        bare = re.split(r"\d", name, maxsplit=1)[0]
        form = _FORM_END.search(w)
        if name.startswith(w) or (form and bare.endswith(form.group()) and has_inserted_letters(word, product)):
            unsure = unsure or raw_word(next(t for t in texts if word in t), word)
    return unsure


def is_other_drug(ctx: ToolContext, product: str, ingredients: Sequence[str] = ()) -> bool:
    """답의 근거로 쓰면 안 되는 제품인지. 그런 제품은 ctx.unsure에 모아 '혹시 이 약?'으로 묻는 데 쓴다."""
    word = unsure_word(ctx, product, ingredients)
    if word is None:
        return False
    hit = (word, re.split(r"\d", compact_name(product), maxsplit=1)[0])
    if hit not in ctx.unsure:
        ctx.unsure.append(hit)
    return True


# 이름 후보마다 받아 올 수 (질문에 나오지 않은 약을 거르고도 남게 넉넉히)
_NAME_POOL = 10
