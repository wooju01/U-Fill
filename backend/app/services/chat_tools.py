"""F07 AI 채팅 에이전트가 쓰는 도구.

도구는 기존 기능(검색·식약처 약 설명서·백과사전·내 약·DUR 규칙)을 그대로 부르고,
결과를 AI가 읽을 글(observation)로 바꾼다. 어떤 도구를 어떤 순서로 부를지는 에이전트(services/chat.py)가 정한다.
판정(병용금기·효능군 중복)은 rules/가 하고, AI는 그 결과를 설명만 한다.
FastAPI·DB에 의존하지 않는다 — 필요한 것은 ToolContext로 받는다.
"""

import logging
import re
import threading
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import datetime

from app.providers.drug_label.base import DrugLabel, DrugLabelProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.web_search.base import WebSearchProvider
from app.providers.web_search.text import keywords
from app.rag.retriever import Retriever
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.date_memos import DateMemosRepository
from app.repositories.drugs import DrugsRepository
from app.repositories.medications import MedicationsRepository
from app.rules.chat_guard import ANIMAL_WORDS, FOOD_WORDS, interaction_warning
from app.rules.interaction_rules import MedItem, find_contraindications, find_efficacy_duplicates, taboo_matches
from app.rules.symptoms import (
    ALCOHOL_TALK,
    CONSULT_ONLY,
    SymptomDrug,
    alcohol_quote,
    efficacy_quote,
    pick_drugs,
    symptom_evidence,
    symptom_observation,
    symptom_phrase,
    symptom_query_terms,
)
from app.schemas.chat import ChatSource, LabelSource, WebSource
from app.schemas.drugs import DrugDetail

logger = logging.getLogger(__name__)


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
    profile_id: str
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
    # 실제 DUR 병용금기 조회 (약 번호, 품목기준코드) → (상대 성분별 묶음, 전체 건수, 일부만인지).
    # 상세 화면과 같은 함수: DB에 저장된 게 있으면 DB, 없으면 DUR API를 불러 저장한다. 비우면 mock 규칙만 쓴다
    combo_taboos: Callable[[int, str], tuple[list[dict], int, bool]] | None = None
    # 내 정보의 진찰기록·일자메모 (날짜별 내 기록 조회용). 없으면 약 목록만 쓴다
    care_visits: CareVisitsRepository | None = None
    date_memos: DateMemosRepository | None = None
    # 우리 DB를 쓰는 도구는 이 잠금 안에서 하나씩 돈다 (run_tool). 저장소·검색기가 요청 하나의 DB 세션을 같이 쓰는데,
    # 여러 약을 동시에 찾을 때 세션을 여러 스레드가 함께 쓰면 안 된다. replace()로 만든 약별 ctx도 같은 잠금을 쓴다
    db_lock: threading.Lock = field(default_factory=threading.Lock)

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
    # 찾은 약이 전문의약품인지 (식약처 허가정보) — 답변에서 '복용을 중단하세요'를 바꾸는 데 쓴다
    prescription: bool = False
    # 병용 규칙이 찾은 경고: ((약마다 이름 후보들), 사용자에게 보여 줄 경고 문장). AI가 빠뜨려도 답에 넣는다
    warnings: list[tuple[tuple[tuple[str, ...], ...], str]] = field(default_factory=list)
    # 증상으로 약 찾기: 답 아래에 규칙이 붙일 근거(효능 원문 목록)와 찾은 약 이름 (AI 답에서 목록 밖의 약을 거른다)
    appendix: str = ""
    drug_names: tuple[str, ...] | None = None

    @property
    def from_web(self) -> bool:
        return bool(self.web_sources)


# 동물을 말했을 때만 동물용 약을 찾는다 (DB에 동물용 약이 8천여 건이라 사람 약 질문에 섞이지 않게)
_ANIMAL_WORDS = ANIMAL_WORDS  # rules/chat_guard와 같은 목록 (수의사 문구 바꾸기에도 씀)
# 이름 후보마다 받아 올 수 (질문에 나오지 않은 약을 거르고도 남게 넉넉히)
_NAME_POOL = 10


def _mentions(drug: DrugDetail, text: str, words: list[str]) -> bool:
    """약이 질문에 나왔는지: 질문 낱말이 제품명에 그대로 들어 있거나, 제품명 첫 낱말·성분 이름이 질문에 있다.

    제품명 오타 허용(pg_trgm)·의미 검색으로 걸린 약은 다른 약일 수 있어 근거로 쓰지 않는다
    (의료 정보라 비슷한 다른 약으로 답하면 위험 — 오타는 '혹시 이 약?' 제안으로 따로 다룬다).
    """
    name = drug.product_name.replace(" ", "")
    head = drug.product_name.split(" ")[0]
    return (
        any(len(w) >= 2 and w.replace(" ", "") in name for w in words)
        or (len(head) >= 2 and head in text)
        or any(len(i) >= 2 and i in text for i in drug.ingredients)
    )


# 이름 뒤에 제형·함량만 붙은 기본 제품 ('타이레놀' → 타이레놀정500밀리그람 O, 우먼스타이레놀정·타이레놀콜드-에스정 X)
_BASIC_REST = re.compile(
    r"(?:연질|경질)?(?:정|캡슐|산|시럽|액|현탁액|과립|츄어블|정제)?\s*[\d.,]*\s*(?:밀리그램|밀리그람|mg|그램|g)?"
)


# 질문이 말한 제형 ('타이레놀정500밀리그람', AI가 띄어 쓴 '타이레놀 정 500mg')
_ASKED_FORM = re.compile(r"(연질캡슐|경질캡슐|캡슐|현탁액|시럽|과립|정|산|액)(?=\s|\d|$|mg|밀리|[?？!.,])")


def asked_form(text: str) -> str | None:
    m = _ASKED_FORM.search(text or "")
    return m.group(1) if m else None


def _rank(drug: DrugDetail, words: list[str], form: str | None = None) -> tuple[bool, bool, bool, int]:
    """질문 낱말로 시작하는 이름 → 질문이 말한 제형 → 제형·함량만 붙은 기본 제품 → 짧은 이름 순.

    실측: '타이레놀정500밀리그람 뭐야?'에 AI가 '타이레놀 정 500mg'으로 찾아 가루약 타이레놀산500밀리그램이 먼저 나옴.
    """
    name = re.sub(r"\(.*?\)", "", drug.product_name).replace(" ", "")
    starts = [w for w in words if name.startswith(w.replace(" ", ""))]
    rests = [name[len(w.replace(" ", "")) :] for w in starts]
    basic = any(_BASIC_REST.fullmatch(rest) for rest in rests)
    other_form = bool(form) and not any(rest.startswith(form) or rest == "" and name.endswith(form) for rest in rests)
    return (not starts, other_form, not basic, len(name))


def _find_drugs(ctx: ToolContext) -> list[DrugDetail]:
    """검색어에 나온 약을 우리 약 데이터에서 찾는다 (제품명 일치만).

    사람 약 질문에는 동물용 약을 섞지 않는다. 다만 동물을 말했거나, 사람 약이 없고 동물용 약 이름이 질문 낱말로
    시작하면('하트가드 뭐야?') 동물용 약을 쓴다 ('백신 부작용'에 이름 중간에 백신이 든 동물 백신이 걸리지 않게).
    """
    text = ctx.search_text
    words = [w for w in dict.fromkeys([text.strip(), *keywords(text, limit=5)]) if len(w) >= 2]
    animal = bool(_ANIMAL_WORDS.search(ctx.asked))
    found: dict[int, DrugDetail] = {}
    for q in words:
        for hit in ctx.retriever.search_by_name(q, None, _NAME_POOL):
            if hit.drug_id in found:
                continue
            drug = ctx.drug_repo.get_drug(hit.drug_id)
            if drug and _mentions(drug, text, words):
                found[drug.id] = drug
    people = [d for d in found.values() if d.kind != "animal"]
    animals = [d for d in found.values() if d.kind == "animal"]
    if not animal:
        animals = [d for d in animals if not _rank(d, words)[0]] if not people else []
    drugs = animals + people if animal else people or animals
    # 제형을 말하지 않았으면 가장 흔한 정제를 먼저 ('타이레놀 뭐야?' → 이름 길이가 같은 타이레놀산보다 타이레놀정)
    form = asked_form(ctx.last_question or "") or asked_form(text) or "정"
    return sorted(drugs, key=lambda d: (animal and d.kind != "animal", *_rank(d, words, form)))[: ctx.top_k]


def has_our_drug(ctx: ToolContext) -> bool:
    """질문에 우리 약 데이터의 약 이름이 제대로 들어 있는지 (관련 없는 질문으로 보기 전에 확인).

    검색(_find_drugs)보다 엄격하게 본다: 제품명이 3글자 이상 질문 낱말로 시작하거나, 낱말 뒤에 제형·함량만 붙은 이름
    ('타이레놀' → 타이레놀정500밀리그람), 제품명 전체, 성분 이름이 질문에 있을 때만. 제품명 첫 낱말만 맞는 약은 약으로 보지 않는다
    (실측: '내일 서울 날씨 어때?'의 '서울'에 서울콕스·서울비타액이 걸림).
    """
    text = ctx.search_text.replace(" ", "")
    words = [w.replace(" ", "") for w in keywords(ctx.search_text, limit=5) if len(w) >= 2]
    with ctx.db_lock:
        drugs = _find_drugs(ctx)
    for drug in drugs:
        name = re.sub(r"\(.*?\)", "", drug.product_name).replace(" ", "")
        if name and name in text:
            return True
        # 이름 앞부분이 3글자 이상 맞거나('판콜에이' → 판콜에이내복액), 뒤에 제형·함량만 붙은 이름 ('서울' 두 글자는 아님)
        if any(name.startswith(w) and (len(w) >= 3 or _BASIC_REST.fullmatch(name[len(w) :])) for w in words):
            return True
        if any(len(i) >= 2 and i in ctx.search_text for i in drug.ingredients):
            return True
    return False


def _drug_section(drug: DrugDetail, section_type: str) -> str:
    return "\n".join(s.body for s in drug.sections if s.section_type == section_type)


def _our_drug_result(drugs: list[DrugDetail], question: str) -> ToolResult:
    """찾은 약 중 첫 약의, 질문에 맞는 항목을 식약처 설명서와 같은 형식으로 넘긴다.

    질문한 항목이 이 약 자료에 하나도 없거나, 약을 통째로 물었는데 기본 항목이 3개도 안 되면(DUR만 있는 전문의약품 등)
    빈 결과로 넘겨 식약처 설명서(허가정보: 부작용·상호작용 전문)를 찾게 한다.
    """
    drug = drugs[0]
    others = [d.product_name for d in drugs[1:]]
    sources = list(dict.fromkeys(s.source for s in drug.sections)) or [drug.source]
    head = f"[{' · '.join(sources)}] {drug.product_name} ({drug.company_name or '업체 정보 없음'})"
    if drug.kind == "animal":
        # 동물용 약 자료는 허가정보(구분·성분·업체 등)뿐이다 — 효능·부작용이 없다고 분명히 적는다
        lines = [head, f"- 허가정보: {_drug_section(drug, '허가정보')}"]
        if drug.permit_status:
            lines.append(f"- 허가 상태: {drug.permit_status}")
        lines.append("- 이 자료에는 효능·용법·부작용 항목이 없습니다.")
        if others:
            lines.append(f"- 같은 이름으로 찾은 다른 제품: {', '.join(others)}")
        sources_out = [ChatSource(drug_id=drug.id, kind=drug.kind, product_name=drug.product_name, section_type="허가정보", source=sources[0])]
        return ToolResult("\n".join(lines), sources=sources_out)

    asked = asked_topics(question)
    present = [t for t in _topics(question) if _drug_section(drug, t)]
    if (asked and not present) or (not asked and len(present) < 3):
        return ToolResult("")
    lines, shown = _section_lines(lambda t: _drug_section(drug, t), question)
    if others:
        lines.append(f"- 같은 이름으로 찾은 다른 제품: {', '.join(others)}")
    section_source = {s.section_type: s.source for s in drug.sections}
    out = [
        ChatSource(drug_id=drug.id, kind=drug.kind, product_name=drug.product_name, section_type=t, source=section_source[t])
        for t in shown
    ]
    return ToolResult("\n".join([head, *lines]), sources=out, prescription=drug.etc_otc == "전문의약품")


def search_our_drugs(ctx: ToolContext) -> ToolResult:
    """우리 약 데이터(F02~F04, MOCK_DRUG_DB=false면 DB)에서 질문의 약을 찾아 질문한 항목을 넘긴다.

    (실측: '각각 부작용은 뭐야?'에 효능·사용법·주의사항만 넘어가 부작용을 AI가 지어냄 → 질문한 항목만 넘긴다)
    """
    drugs = _find_drugs(ctx)
    return _our_drug_result(drugs, ctx.last_question or ctx.asked) if drugs else ToolResult("")


# 질문에 나온 말 → 보여 줄 약 설명서 항목 (맞는 것이 없으면 _DEFAULT_TOPICS)
_TOPICS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"부작용|이상\s*반응"), "부작용"),
    (re.compile(r"같이|함께|상호|병용"), "상호작용"),
    # 술·음식 주의는 e약은요·허가정보에서 주의사항·상호작용에 들어 있다
    (re.compile(r"음식|술|음주|자몽|우유|커피"), "주의사항"),
    (re.compile(r"음식|술|음주|자몽|우유|커피"), "상호작용"),
    (re.compile(r"주의|조심|금기|피해|임신|수유|어린이|노인"), "주의사항"),
    # '탁센 뭐야?'처럼 약을 통째로 물으면 효능만이 아니라 기본 항목(효능·부작용·주의사항)을 넘긴다 (효능만 넘기면 답이 한 줄로 끝남)
    (re.compile(r"효능|효과|어디에"), "효능"),
    (re.compile(r"먹는\s*법|복용|용법|용량|몇|언제|하루"), "사용법"),
    (re.compile(r"보관"), "보관법"),
)
_DEFAULT_TOPICS = ("효능", "사용법", "부작용", "주의사항", "상호작용")
# 항목 하나에서 AI에게 넘길 최대 글자 수 (허가정보 주의사항은 수천 자라 4B 모델 문맥에 맞게 자른다)
_SECTION_LIMIT = 600
# 약을 통째로 물을 때 항목마다 넘길 글자 수. 부작용·주의사항은 번호 항목마다 앞부분만 남겨서(compact_items)
# 뒤쪽 항목까지 들어가게 한다 (실측: 앞 450자만 넘기면 심한 부작용 4개만 들어가고 흔한 발진·두통·구역은 잘림)
_OVERVIEW_LIMITS = {"효능": 200, "사용법": 200, "부작용": 750, "주의사항": 750, "상호작용": 400}
# 번호 항목마다 앞부분만 남길 항목 (상호작용은 짧고, 뒤쪽 괄호에 약 이름이 있어 자르면 약 이름이 빠진다 — 실측)
_COMPACT_TOPICS = {"부작용", "주의사항"}
_OVERVIEW_ITEM = 80


def asked_topics(text: str) -> list[str]:
    """질문이 콕 집어 물은 항목 (부작용·상호작용 등). 없으면 빈 목록."""
    return list(dict.fromkeys(section_type for pattern, section_type in _TOPICS if pattern.search(text)))


def _topics(text: str) -> list[str]:
    return asked_topics(text) or list(_DEFAULT_TOPICS)


# 도구 결과에 그 항목 내용이 있는지 보는 말 ('이 자료에는 부작용 항목이 없습니다' 줄은 빼고 본다).
# 지금은 부작용만 본다: 실제로 지어낸 사례가 부작용이었고, 상호작용·음식·먹는 법은 병용·음식 도구 결과가 다른 말을 써서
# 낱말로 판단하면 있는 자료도 없다고 보게 된다
_TOPIC_EVIDENCE: dict[str, re.Pattern[str]] = {
    "부작용": re.compile(r"부작용|이상\s*반응"),
}
_NO_SECTION_LINE = re.compile(r"^.*항목이 없습니다\.?$", re.MULTILINE)


def missing_topics(question: str, observation: str) -> list[str]:
    """질문이 콕 집어 물은 항목 중 도구 결과에 내용이 전혀 없는 것.

    실측: 식약처 조회가 실패하고 네이버 요약(부작용 없음)만 있을 때 AI에게 부작용을 물으면 증상을 지어냈다.
    """
    text = _NO_SECTION_LINE.sub("", observation)
    return [t for t in asked_topics(question) if t in _TOPIC_EVIDENCE and not _TOPIC_EVIDENCE[t].search(text)]


# 번호 항목의 시작 ('1) ', '12) ', '4. 일반적 주의') — 앞에 공백이나 줄바꿈이 있을 때만
_ITEM_START = re.compile(r"(?:(?<=\s)|^)(?=\d{1,2}[).]\s)")
# 괄호 속 영어 ('(galactose intolerance)') — 같은 말을 한국어로 이미 적었으므로 뺀다
_ENGLISH_NOTE = re.compile(r"\s*\([A-Za-z][^)가-힣]*\)")
_ITEM_BREAK = re.compile(r"[,ㆍ]|\.(?!\d)")


def compact_items(text: str, per_item: int = _OVERVIEW_ITEM) -> str:
    """번호 항목마다 앞부분(per_item자)만 남긴다. 쉼표·마침표에서 끊어 숫자가 잘리지 않게 한다."""
    pieces = [p.strip() for p in _ITEM_START.split(_ENGLISH_NOTE.sub("", text)) if p.strip()]
    out = []
    for piece in pieces:
        piece = re.sub(r"\s+", " ", piece)
        if len(piece) > per_item:
            cut = piece[:per_item]
            # 쉼표·가운뎃점·마침표에서 끊는다 (숫자 속 마침표 '0.02'는 빼고)
            ends = [m.start() for m in _ITEM_BREAK.finditer(cut)]
            end = ends[-1] if ends else -1
            piece = cut[:end] if end > per_item // 3 else cut.rsplit(" ", 1)[0]
            # 괄호 안에서 끊기면 괄호 앞에서 끊는다 ('호산구성 폐렴(0' 처럼 숫자가 잘려 남지 않게)
            if piece.rfind("(") > piece.rfind(")"):
                piece = piece[: piece.rfind("(")]
            piece = piece.rstrip(" ,.") + " …"
        out.append(piece)
    return "\n".join(out)


def shorten(text: str, limit: int = _SECTION_LIMIT) -> str:
    """문장 끝에서 자른다 (숫자가 잘려 다른 숫자처럼 보이지 않도록)."""
    if len(text) <= limit:
        return text
    cut = text[:limit]
    end = max(cut.rfind(". "), cut.rfind(".\n"), cut.rfind("다."), cut.rfind("\n"))
    return (cut[: end + 1] if end > limit // 3 else cut.rsplit(" ", 1)[0]).rstrip() + " …(이하 생략)"


def _section_lines(section_of: Callable[[str], str], question: str) -> tuple[list[str], list[str]]:
    """질문에 맞는 항목 줄과 실제로 넣은 항목. 물은 항목이 없으면 없다고 적는다 (식약처 설명서·우리 약 정보 공통)."""
    lines: list[str] = []
    shown: list[str] = []
    overview = not asked_topics(question)
    for section_type in _topics(question):
        body = section_of(section_type)
        if body:
            if overview:
                body = compact_items(body) if section_type in _COMPACT_TOPICS else body
                text = shorten(body, _OVERVIEW_LIMITS[section_type])
            else:
                text = shorten(body)
            lines.append(f"- {section_type}: {text}")
            shown.append(section_type)
        else:
            lines.append(f"- {section_type}: 이 자료에는 {section_type} 항목이 없습니다.")
    return lines, shown


def _label_result(labels: list[DrugLabel], question: str) -> ToolResult:
    """찾은 약 설명서 중 첫 제품의, 질문에 맞는 항목만 AI에게 넘긴다. 물은 항목이 없으면 없다고 적는다."""
    label = labels[0]
    body_lines, shown = _section_lines(label.section, question)
    lines = [f"[{label.source}] {label.product_name} ({label.company_name})", *body_lines]
    if len(labels) > 1:
        lines.append(f"- 같은 이름으로 찾은 다른 제품: {', '.join(lb.product_name for lb in labels[1:])}")
    sources = [LabelSource(product_name=label.product_name, section_type=t, source=label.source, url=label.url) for t in shown]
    return ToolResult("\n".join(lines), label_sources=sources, prescription=label.prescription)


# 약 이름이 아닌 음식 낱말(rules/chat_guard). 식약처 약 이름 검색에 넣지 않는다
# (실측: '타이레놀 콜라'에서 타이레놀 조회가 비자 '콜라'로 콜라잘캡슐을 찾아 그 설명서로 답함)


def lookup_drug_label(ctx: ToolContext) -> ToolResult:
    """식약처 약 설명서 (e약은요 → 의약품 제품 허가정보). 부작용·상호작용까지 있는 공식 자료."""
    query = " ".join(w for w in ctx.search_text.split() if re.sub(r"(이랑|랑|하고|와|과|은|는|이|가|을|를|도)$", "", w) not in FOOD_WORDS)
    labels = ctx.label.lookup(query) if query else []
    ctx.found_labels.extend(labels)
    return _label_result(labels, ctx.last_question or ctx.asked) if labels else ToolResult("")


def search_encyclopedia(ctx: ToolContext) -> ToolResult:
    """백과사전(네이버 지식백과·위키백과) 검색 — MCP 서버. 확인되지 않은 정보로 취급한다."""
    results = ctx.web.search(ctx.search_text, ctx.web_max_results)
    text = "\n".join(f"- {r.title}: {r.snippet}" for r in results)
    return ToolResult(text, web_sources=[WebSource(title=r.title, url=r.url) for r in results])


def get_my_meds(ctx: ToolContext) -> ToolResult:
    """내가 등록한 복약 목록 (F01)."""
    if not ctx.profile_id:
        return ToolResult("- 로그인하지 않아 내 약 목록을 볼 수 없습니다. 로그인한 뒤 '내 약 목록'에 약을 등록하면 확인할 수 있어요.")
    meds = ctx.my_meds.list(ctx.profile_id)
    if not meds:
        return ToolResult("- 등록된 약이 없습니다.")
    lines = [
        f"- {m.drug_name}: {', '.join(m.time_slots) or (f'조제일 {m.dispense_date}' if m.dispense_date else '복용 시간 미등록')}"
        + (f" (메모: {m.memo})" if m.memo else "")
        for m in meds
    ]
    return ToolResult("[내 복약 목록]\n" + "\n".join(lines))


# 날짜는 YYYYMMDD 8자리 실제 날짜만 받는다
_DAY_RE = re.compile(r"^\d{8}$")


def _parse_day(digits: str) -> str | None:
    """숫자만 남겨 YYYYMMDD 실제 날짜면 돌려준다. 아니면 None."""
    digits = "".join(ch for ch in (digits or "") if ch.isdigit())
    if not _DAY_RE.match(digits):
        return None
    try:
        datetime(int(digits[:4]), int(digits[4:6]), int(digits[6:8]))
    except ValueError:
        return None
    return digits


# 검색어에서 날짜를 찾는 모양 (20260725, 2026-07-25, 2026년 7월 25일)
_DATE_PATTERNS = (
    re.compile(r"(\d{4})\s*년\s*(\d{1,2})\s*월\s*(\d{1,2})\s*일"),
    re.compile(r"(\d{4})[-./](\d{1,2})[-./](\d{1,2})"),
    re.compile(r"(?<!\d)(\d{8})(?!\d)"),
)


def _parse_dates(text: str, limit: int = 10) -> list[str]:
    """글에서 날짜(YYYYMMDD)를 순서대로 뽑는다. 실제 달력에 있는 날짜만, 최대 limit개."""
    found: list[str] = []
    for pattern in _DATE_PATTERNS:
        for match in pattern.finditer(text or ""):
            groups = match.groups()
            digits = groups[0] if len(groups) == 1 else f"{int(groups[0]):04d}{int(groups[1]):02d}{int(groups[2]):02d}"
            day = _parse_day(digits)
            if day is not None and day not in found:
                found.append(day)
            if len(found) >= limit:
                return found
    return found


# 날짜 목록에 보여 줄 최대 날짜 수
_RECORD_DATES_LIMIT = 30


def list_my_record_dates(ctx: ToolContext) -> ToolResult:
    """내 정보에 기록이 있는 날짜 목록 (약·진찰·메모). 날짜를 정해 기록을 볼 때 먼저 쓴다."""
    if not ctx.profile_id:
        return ToolResult("- 로그인하지 않아 내 기록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 기록을 저장하면 확인할 수 있어요.")
    counts: dict[str, dict[str, int]] = {}

    def mark(day: str, kind: str) -> None:
        if not _parse_day(day):
            return
        slot = counts.setdefault(day, {"med": 0, "visit": 0, "memo": 0})
        slot[kind] += 1

    if ctx.my_meds is not None:
        for med in ctx.my_meds.list(ctx.profile_id):
            mark(med.dispense_date, "med")
    if ctx.care_visits is not None:
        for visit in ctx.care_visits.list(ctx.profile_id):
            mark(visit.visit_date, "visit")
    if ctx.date_memos is not None:
        for memo in ctx.date_memos.list(ctx.profile_id):
            mark(memo.memo_date, "memo")
    if not counts:
        return ToolResult("- 내 정보에 저장된 기록이 없습니다.")
    days = sorted(counts, reverse=True)
    lines = []
    for day in days[:_RECORD_DATES_LIMIT]:
        slot = counts[day]
        parts = []
        if slot["med"]:
            parts.append(f"약 {slot['med']}개")
        if slot["visit"]:
            parts.append(f"진찰 {slot['visit']}개")
        if slot["memo"]:
            parts.append("메모 있음")
        lines.append(f"- {day}: {' · '.join(parts)}")
    if len(days) > _RECORD_DATES_LIMIT:
        lines.append(f"- 그 외 {len(days) - _RECORD_DATES_LIMIT}개 날짜")
    return ToolResult("[내 기록 날짜]\n" + "\n".join(lines))


def _med_record_line(med) -> str:
    """날짜별 조회에 보여 줄 약 한 줄."""
    name = med.drug_name or med.product_name
    info = " ".join(
        part
        for part in [
            f"1회 {med.dose_once}" if med.dose_once else "",
            f"1일 {med.doses_daily}회" if med.doses_daily else "",
            f"{med.days_total}일분" if med.days_total else "",
            "→".join(p for p in [med.prescriber, med.dispenser] if p),
        ]
        if part
    )
    return f"- 약: {name}" + (f" ({info})" if info else "")


def _visit_record_line(visit) -> str:
    """날짜별 조회에 보여 줄 진찰 한 줄."""
    where = " ".join(p for p in [visit.institution, visit.department, visit.visit_type] if p)
    return f"- 진찰: {visit.disease_name or '상병명 없음'}" + (f" ({where})" if where else "")


# 한 번에 불러올 최대 날짜 수 (검색어 40자 안에 넉넉히 들어간다)
_RECORD_DATES_QUERY_LIMIT = 10


def get_my_records_by_dates(ctx: ToolContext) -> ToolResult:
    """고른 날짜(YYYYMMDD)의 복약·진찰·메모. 날짜 목록은 '내 기록 날짜 목록'으로 먼저 확인한다."""
    if not ctx.profile_id:
        return ToolResult("- 로그인하지 않아 내 기록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 기록을 저장하면 확인할 수 있어요.")
    dates = _parse_dates(ctx.search_text) or _parse_dates(f"{ctx.question} {ctx.last_question}")
    if not dates:
        return ToolResult("")
    meds = ctx.my_meds.list(ctx.profile_id) if ctx.my_meds is not None else []
    visits = ctx.care_visits.list(ctx.profile_id) if ctx.care_visits is not None else []
    memos = ctx.date_memos.list(ctx.profile_id) if ctx.date_memos is not None else []
    blocks = []
    for day in dates[:_RECORD_DATES_QUERY_LIMIT]:
        lines = [_med_record_line(m) for m in meds if m.dispense_date == day]
        lines += [_visit_record_line(v) for v in visits if v.visit_date == day]
        lines += [f"- 메모: {memo.text}" for memo in memos if memo.memo_date == day and memo.text]
        blocks.append(f"[{day}]\n" + ("\n".join(lines) if lines else "- 기록 없음"))
    return ToolResult("\n".join(blocks))


# "내 약", "내가 먹는" 처럼 사용자 자신의 약을 가리키는 말
_MY_MEDS_WORDS = re.compile(r"내\s*약|내가\s*(먹는|먹고|복용)|복용\s*중")

def _named(drug, words: list[str]) -> str | None:
    """우리 데이터의 약이 질문 낱말(약 이름·성분 이름)과 맞으면 부를 이름. 성분으로 맞았으면 질문 낱말 ('와파린')."""
    for w in words:
        if w in drug.product_name:
            return drug.product_name
        if w in drug.ingredients:
            return w
    return None


def _my_drugs(ctx: ToolContext) -> list[DrugDetail]:
    """내 복약 목록의 약 중 약 정보가 있는 것 (로그인했을 때만).

    내 약의 drug_id는 F01이 우리 약 데이터(MOCK_DRUG_DB=false면 DB) 번호로 등록한다. 가져온 약(심평원)은 drug_id가 없어 빠진다.
    """
    if not ctx.profile_id:
        return []
    return [d for m in ctx.my_meds.list(ctx.profile_id) if m.drug_id is not None and (d := ctx.drug_repo.get_drug(m.drug_id))]


# 병용금기 사유는 길 수 있어 근거에는 앞부분만
_TABOO_REASON_MAX = 120
# 약 하나만 물었을 때 근거로 넘길 병용금기 성분 수
_TABOO_LIST_MAX = 8


def _squash(text: str) -> str:
    return re.sub(r"\s+", "", text or "")


def _taboo_matches(taboo: dict, item: MedItem) -> bool:
    """병용금기 상대 성분·제품이 이 약(이름·성분)과 같은지 (조합 경고 F08과 같은 규칙)."""
    return taboo_matches(taboo, item.name, item.ingredients)


def _real_taboos(ctx: ToolContext, drug: DrugDetail) -> list[dict]:
    """질문의 약 하나의 실제 DUR 병용금기 (사람 약·품목기준코드가 있을 때만). 조회 실패는 빈 목록 (mock 규칙·설명서로 넘어간다)."""
    if ctx.combo_taboos is None or drug.kind != "human" or not drug.item_code:
        return []
    try:
        items, _total, _truncated = ctx.combo_taboos(drug.id, drug.item_code)
    except Exception:
        logger.exception("채팅 병용금기 조회 실패 (drug_id=%s)", drug.id)
        return []
    return items


def _taboo_hits(
    ctx: ToolContext, asked: list[tuple[str, DrugDetail]], others: list[MedItem], words: list[str]
) -> tuple[list[tuple[str, MedItem, dict]], dict[str, list[dict]]]:
    """실제 DUR 병용금기에서 (질문의 약 이름, 상대 약, 금기) 짝을 찾는다. 상대는 다른 약(질문·내 약) 또는 질문 낱말.

    돌려주는 두 번째 값: 약마다 병용금기 전체 (약 하나만 물었을 때 목록으로 넘긴다).
    """
    hits: list[tuple[str, MedItem, dict]] = []
    taboos_by_name: dict[str, list[dict]] = {}
    for name, drug in asked:
        taboos = _real_taboos(ctx, drug)
        if not taboos:
            continue
        taboos_by_name[name] = taboos
        own = {_squash(x) for x in (name, drug.product_name, *drug.ingredients)}
        partners = [o for o in others if o.name not in (name, drug.product_name)]
        # 우리 데이터에 없는 낱말도 상대가 될 수 있다 ('자렐토랑 아스피린' — 아스피린이 DB에 없어도 금기 성분 이름과 맞으면)
        covered = {_squash(x) for o in partners for x in (o.name, *o.ingredients)}
        partners += [
            MedItem(w, (w,)) for w in words
            if len(w) >= 2 and _squash(w) not in own and not any(_squash(w) in c for c in covered | own)
        ]
        for partner in partners:
            for taboo in taboos:
                if _taboo_matches(taboo, partner):
                    hits.append((name, partner, taboo))
                    break
    return hits, taboos_by_name


def _taboo_list(name: str, taboos: list[dict]) -> str:
    """약 하나만 물었을 때: 함께 쓰면 안 되는 성분 목록 (식약처 DUR)."""
    lines = [f"[식약처 DUR 병용금기] {name} — 함께 쓰면 안 되는 성분 {len(taboos)}개"]
    lines += [f"- {t['ingredient']}: {(t.get('reason') or '').strip()[:_TABOO_REASON_MAX]}" for t in taboos[:_TABOO_LIST_MAX]]
    if len(taboos) > _TABOO_LIST_MAX:
        lines.append(f"- 그 밖에 {len(taboos) - _TABOO_LIST_MAX}개 성분이 더 있습니다.")
    lines.append("- 이 목록에 없다고 함께 먹어도 안전하다는 뜻은 아닙니다.")
    return "\n".join(lines)


def check_interactions(ctx: ToolContext) -> ToolResult:
    """내 약 + 질문에 나온 약을 DUR 규칙으로 확인한다 (F08 병용금기, F09 효능군 중복). 판정은 규칙이 한다.

    질문의 약에 대한 경고를 못 찾으면 '경고 없음'으로 답하지 않고 빈 결과를 돌려 식약처 설명서의 상호작용으로 넘어간다
    (실측: '와파린이랑 아스피린 같이 먹어도 돼?'에 "등록된 규칙에서 확인된 경고가 없어요"로 끝남 — 출혈 위험 조합).
    """
    words = keywords(ctx.asked, limit=5)
    mine = bool(_MY_MEDS_WORDS.search(ctx.asked))
    # mock 예시 규칙(와파린+아스피린 등)은 약 데이터가 mock일 때만 (실제 데이터에 예시 경고가 섞이지 않게)
    rules = ctx.client.get_dur_rules() if ctx.client is not None else []
    # 질문에 나온 약: 우리 데이터에서 이름·성분이 질문 낱말과 맞는 것만 (벡터 검색은 관련 없는 약도 돌려준다)
    asked = []
    asked_named: list[tuple[str, DrugDetail]] = []
    seen_words: set[str | None] = set()
    asked_items: list[MedItem] = []
    for drug in _find_drugs(ctx):
        name = _named(drug, words)
        # 질문의 같은 낱말에 걸린 약('자렐토' → 자렐토정10·15·20밀리그램)은 하나만 쓴다 (실측: 세 제품을 서로 비교하느라
        # '자렐토랑 같이 먹으면 안 되는 약?'에 병용금기 목록을 못 넘김. 채팅이 저장한 약은 성분 칸이 비어 성분으로는 못 가림)
        word = next((w for w in words if w in drug.product_name or w in drug.ingredients), None)
        if word in seen_words:
            continue
        seen_words.add(word)
        if name and drug not in asked:
            asked.append(drug)
            # 병용금기 경고는 사용자가 부른 이름으로 ('자렐토정10밀리그램(리바록사반)와' 대신 '자렐토와')
            asked_named.append((word or name, drug))
            asked_items.append(MedItem(name, tuple(drug.ingredients), drug.efficacy_group))
    # 우리 데이터에 없는 낱말이 규칙의 성분 이름이면 그 성분으로 본다 (DUR 규칙은 성분 기준 — '와파린', '아스피린')
    covered = {x for d in asked for x in (d.product_name, *d.ingredients)}
    rule_ingredients = {x for r in rules if r.rule_type == "병용금기" for x in (r.ingredient_a, r.ingredient_b)}
    asked_items += [MedItem(w, (w,)) for w in words if w in rule_ingredients and not any(w in c for c in covered)]
    # 질문의 약을 하나도 못 알아보면 내 약끼리만 비교한 결과로 답하지 않는다
    # ('판콜이랑 같이 먹으면 안 되는 약?'에 내 약 두 개의 결과를 보여 주면 판콜 이야기처럼 보인다) → 다른 자료로 넘어간다
    if not asked_items and not mine:
        return ToolResult("")

    # 내 약은 '내 약'을 물었을 때만 섞는다 (실측: 묻지 않은 내 약이 [확인한 약]에 끼어 AI가 그 약 이야기를 함)
    my_drugs = _my_drugs(ctx) if mine else []
    items = list(asked_items)
    names = {i.name for i in items}
    items += [
        MedItem(d.product_name, tuple(d.ingredients), d.efficacy_group)
        for d in my_drugs
        if d.product_name not in names and not set(d.ingredients) & {x for i in asked_items for x in i.ingredients}
    ]
    # 실제 DUR 병용금기 (식약처): 질문의 약마다 조회해 상대 약(질문의 다른 약·질문 낱말·내 약)과 맞춘다
    real_hits, taboos_by_name = _taboo_hits(ctx, asked_named, items, words)
    # 부른 이름('자렐토')도 제품명·성분으로 알아보게 (AI 답에 어느 이름을 써도 경고가 들어갔는지 확인)
    called = {n: (n, d.product_name, *d.ingredients) for n, d in asked_named}
    real_partners = [p for _, p, _ in real_hits if p.name not in {i.name for i in items}]
    items += [p for i, p in enumerate(real_partners) if p.name not in {x.name for x in real_partners[:i]}]
    if len(items) < 2:
        # 약 하나만 물었으면('자렐토랑 같이 먹으면 안 되는 약?') 그 약의 병용금기 성분 목록을 근거로 넘긴다
        if len(asked_named) == 1 and asked_named[0][0] in taboos_by_name:
            name = asked_named[0][0]
            return ToolResult(_taboo_list(name, taboos_by_name[name]))
        return ToolResult("- 확인할 약이 2개 이상 필요합니다. 내 약을 등록하거나 약 이름을 함께 적어 주세요.") if mine else ToolResult("")

    asked_names = {i.name for i in asked_items}
    contra = find_contraindications(items, rules)
    dup = find_efficacy_duplicates(items, rules)
    if not mine:
        # 내 약을 묻지 않았으면 질문의 약이 들어간 경고만
        contra = [h for h in contra if {h.item_a, h.item_b} & asked_names]
        dup = [h for h in dup if set(h.item_names) & asked_names]
    # 실제 DUR에서 찾은 짝은 mock 규칙과 겹치면 한 번만
    real_pairs = {frozenset((a, p.name)) for a, p, _ in real_hits}
    contra = [h for h in contra if frozenset((h.item_a, h.item_b)) not in real_pairs]
    lines = [f"[확인한 약] {', '.join(i.name for i in items)}"]
    lines += [
        f"- 병용금기(식약처 DUR): {a} + {p.name} ({t['ingredient']}) — {(t.get('reason') or '').strip()[:_TABOO_REASON_MAX]}"
        for a, p, t in real_hits
    ]
    lines += [f"- 병용금기: {h.item_a} + {h.item_b} ({h.ingredient_a}·{h.ingredient_b}) — {h.description}" for h in contra]
    lines += [f"- 효능군 중복: {h.efficacy_group} ({', '.join(h.item_names)}) — {h.description}" for h in dup]
    aliases = {i.name: (i.name, *i.ingredients) for i in items} | called
    warnings = [
        ((aliases[a], aliases[p.name]), interaction_warning((a, p.name), (t.get("reason") or "").strip()[:_TABOO_REASON_MAX], "병용금기"))
        for a, p, t in real_hits
    ]
    warnings += [
        ((aliases[h.item_a], aliases[h.item_b]), interaction_warning((h.item_a, h.item_b), h.description, "병용금기"))
        for h in contra
    ]
    warnings += [
        (tuple(aliases[n] for n in h.item_names), interaction_warning(h.item_names, h.description, "효능군중복"))
        for h in dup
    ]
    if len(lines) == 1:
        if not mine:
            return ToolResult("")
        lines.append("- 등록된 규칙에서 확인된 경고가 없습니다. (경고가 없다고 안전하다는 뜻은 아닙니다)")
    else:
        lines.append("- 위에 없는 조합은 등록된 규칙에 해당하지 않을 뿐, 안전하다는 뜻은 아닙니다.")
    return ToolResult("\n".join(lines), warnings=warnings)


def find_drugs_by_symptom(ctx: ToolContext) -> ToolResult:
    """증상 → 식약처 e약은요 효능 검색. AI는 검색어에 증상 낱말을 적고, 약은 규칙이 고른다(효능 첫 문장에 그 증상이 있는 약).

    AI가 사전에 없는 표현을 해석해 적은 구절('눈의 피로')을 먼저 찾고, 없으면 사전 낱말로 찾는다.
    어지러움처럼 원인이 여러 가지인 증상은 찾지 않고 상담 안내만 넘긴다.
    """
    question = ctx.last_question or ctx.asked
    terms = symptom_query_terms(ctx.search_text, question)
    consult = [CONSULT_ONLY[t] for t in terms if t in CONSULT_ONLY]
    terms = [t for t in terms if t not in CONSULT_ONLY]
    found: dict[str, list[DrugLabel]] = {}
    phrase = symptom_phrase(ctx.search_text)
    if phrase and phrase not in terms and phrase not in CONSULT_ONLY and (labels := ctx.label.find_by_efficacy(phrase)):
        found = {phrase: labels}
    else:
        found = {term: ctx.label.find_by_efficacy(term) for term in terms}
    # 아무것도 못 찾으면 결과 없음 → AI가 다음 자료를 고르고, 끝내 자료가 없으면 일반 건강 정보로 답한다
    # (예전에는 '찾지 못함' 문장을 결과로 넘겨 AI가 그 한 줄만 보고 답했음)
    if not consult and not any(found.values()):
        return ToolResult("")
    by_name = {label.product_name: label for labels in found.values() for label in labels}
    picked = pick_drugs(
        {
            term: [
                SymptomDrug(label.product_name, label.section("효능"), f"{label.section('주의사항')}\n{label.section('상호작용')}")
                for label in labels
            ]
            for term, labels in found.items()
        }
    )
    labels = [by_name[d.name] for d in picked]
    # 찾은 설명서는 응답 뒤에 우리 약 데이터에 저장한다 (다음에 그 약 이름을 물으면 우리 DB에서 찾음)
    ctx.found_labels.extend(labels)
    # 근거 카드: 약마다 효능 원문, 술 이야기면 음주 주의 원문도 (누르면 의약품안전나라 설명서)
    sources: list[LabelSource] = []
    for drug, label in zip(picked, labels, strict=True):
        cite = {"product_name": label.product_name, "source": label.source, "url": label.url}
        sources.append(LabelSource(section_type="효능", quote=efficacy_quote(drug), **cite))
        if ALCOHOL_TALK.search(question) and (quote := alcohol_quote(drug)):
            sources.append(LabelSource(section_type="주의사항", quote=quote, **cite))
    # 근거 문구에는 약이 나온 낱말만 ('눈이·침침'처럼 결과 없는 낱말까지 보이지 않게)
    shown = [t for t, labels in found.items() if labels] or list(found)
    return ToolResult(
        symptom_observation(shown, picked, question, consult),
        label_sources=sources,
        appendix=symptom_evidence(shown, picked, question, consult),
        drug_names=tuple(d.name for d in picked),
    )


@dataclass(frozen=True)
class Tool:
    name: str
    label: str  # 화면에 보여 줄 이름
    description: str  # AI가 도구를 고를 때 읽는 설명
    run: Callable[[ToolContext], ToolResult]


TOOLS: dict[str, Tool] = {
    t.name: t
    for t in (
        Tool("search_our_drugs", "우리 약 정보 검색", "우리 서비스에 등록된 약 정보(효능·사용법·주의사항·부작용). 약 질문이면 가장 먼저 쓴다", search_our_drugs),
        Tool(
            "lookup_drug_label",
            "식약처 약 설명서",
            "식약처 공식 약 설명서(e약은요·허가정보). 부작용·상호작용·주의사항(술·음식 주의 포함)이 있다. 우리 약 정보에 없거나 술·음식과 같이 먹어도 되는지 물을 때",
            lookup_drug_label,
        ),
        Tool("search_encyclopedia", "백과사전 검색", "네이버 지식백과·위키백과 요약(확인되지 않은 정보). 식약처 약 설명서에도 없을 때만 쓴다", search_encyclopedia),
        Tool("get_my_meds", "내 복약 목록", "사용자가 등록한 '내 약', 복용 중인 약, 복용 시간에 대한 질문", get_my_meds),
        Tool("list_my_record_dates", "내 기록 날짜 목록", "내 정보(복약·진찰·메모)에 기록이 있는 날짜 목록. 날짜를 정해 그날 기록을 볼 때 가장 먼저 쓴다", list_my_record_dates),
        Tool("get_my_records_by_dates", "날짜별 내 기록 조회", "고른 날짜의 복약·진찰·메모. 날짜 목록은 '내 기록 날짜 목록'으로 먼저 확인하고 검색어에 날짜(YYYYMMDD)를 적는다", get_my_records_by_dates),
        Tool("check_interactions", "같이 먹어도 되는지 확인", "여러 약을 같이 먹어도 되는지, 겹치는 약이 있는지 (규칙으로 판정)", check_interactions),
        Tool(
            "find_drugs_by_symptom",
            "증상으로 약 찾기",
            "약 이름 없이 증상(두통·졸음·속쓰림 등)을 말하며 쓸 약을 찾을 때. 식약처 설명서 효능에 그 증상이 적힌 약",
            find_drugs_by_symptom,
        ),
    )
}

# 우리 DB(약 데이터·내 약 목록)를 읽는 도구. 식약처·백과사전은 DB를 쓰지 않아 동시에 돌아도 된다
# (식약처 결과 저장은 응답 뒤 백그라운드에서 따로 세션을 열어 한다)
DB_TOOLS = frozenset(
    {"search_our_drugs", "get_my_meds", "check_interactions", "list_my_record_dates", "get_my_records_by_dates"}
)


def run_tool(action: str, ctx: ToolContext) -> ToolResult:
    """도구 하나를 실행한다. DB를 쓰는 도구는 요청 안에서 한 번에 하나씩 (ctx.db_lock)."""
    if action in DB_TOOLS:
        with ctx.db_lock:
            return TOOLS[action].run(ctx)
    return TOOLS[action].run(ctx)


# 약 자체에 대한 질문을 찾는 순서 (AI에게 알려 주고, AI가 결과 없이 멈추면 규칙이 이 순서로 이어 간다)
SEARCH_CHAIN = ("search_our_drugs", "lookup_drug_label", "search_encyclopedia")

# 도구가 필요 없는 인사·감사·잡담
NO_TOOL = "none"
# 모은 결과로 답하기
ANSWER = "answer"
