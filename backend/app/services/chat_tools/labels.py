"""식약처 약 설명서·백과사전: 물은 항목 고르기, 항목 줄이기."""

import re
from collections.abc import Callable

from app.providers.drug_label.base import DrugLabel
from app.rules.chat_guard import FOOD_WORDS, cancelled_note
from app.schemas.chat import LabelSource, WebSource
from app.services.chat_tools.base import ToolContext, ToolResult, is_other_drug, loose_rules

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


def whole_drug_question(text: str) -> bool:
    """약을 통째로 묻는지: 항목을 콕 집지 않았거나 효능(효과)만 물었다.

    효능만 물어도 효능·용법·부작용·주의사항을 함께 항목별로 보여 준다 (실측: '졸피뎀 효과는 뭐야?'에
    허가정보 효능 칸이 한 줄이라 답이 한두 문장으로 끝났고, 사용자는 효능·부작용이 정리돼 나오길 원함)
    """
    return asked_topics(text) in ([], ["효능"])


def _needed_topics(text: str) -> list[str]:
    """찾은 자료에 이 항목이 없으면 다음 자료를 더 찾는다: 콕 집어 물은 항목, 통째로 물었으면 효능·부작용."""
    return ["효능", "부작용"] if whole_drug_question(text) else asked_topics(text)


def _topics(text: str) -> list[str]:
    # (실험 브랜치) 물은 항목을 코드가 고르지 않고 기본 항목을 모두 넘긴다 — 무엇을 쓸지는 AI가 고른다
    # (실측: '게보린 복용한 날 맥주'에서 '복용'만 보고 사용법만 넘겨 술 주의가 빠짐)
    return list(_DEFAULT_TOPICS) if loose_rules() or whole_drug_question(text) else asked_topics(text)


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
    """번호 항목마다 앞부분(per_item자)만 남긴다. 쉼표·마침표에서 끊어 숫자가 잘리지 않게 한다.

    번호 항목이 없는 글(e약은요 — 줄바꿈으로만 나뉨)은 그대로 둔다. 길이는 뒤에서 shorten이 문장 끝에서 자른다.
    (2026-12-18 실측: 글 전체를 한 항목으로 보고 앞 80자만 남겨, 타이레놀 주의사항이 첫 문장만 넘어가고
    '12세 미만 복용 금지'·'임부 또는 수유부는 상의'가 AI에게 가지 않았음)
    """
    if not _ITEM_START.search(text):
        return text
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
    overview = loose_rules() or whole_drug_question(question)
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


# 마약류 구분 값(식약처 허가정보) → 사용자가 알아보는 말. 처방으로 받는 마약류는 대부분 '향정'
_NARCOTIC_NAMES = {"향정": "향정신성의약품", "마약": "마약", "대마": "대마"}
# 자료에 이 표시가 있으면 답 지시에 마약류 안내(narcotic_rule)를 붙인다
NARCOTIC_MARK = "마약류("


def narcotic_label(kind: str | None) -> str:
    """'향정' → '마약류(향정신성의약품)'. 마약류가 아니거나 모르면 빈 글."""
    kind = (kind or "").strip()
    return f"{NARCOTIC_MARK}{_NARCOTIC_NAMES.get(kind, kind)})" if kind else ""


# 함께 찾은 다른 제품 줄의 이름표. (2026-12-18) '같은 이름으로 찾은 다른 제품'이라 적었더니
# AI가 '베아제정은 닥터베아제정이라는 이름으로도 판매'처럼 따로 허가된 제품을 같은 약의 다른 이름으로 말함 (실측 E4B)
OTHER_PRODUCTS = "따로 허가된 다른 제품(같은 약이 아니고, 위 설명서는 이 제품들 것이 아님)"


def _label_result(labels: list[DrugLabel], question: str) -> ToolResult:
    """찾은 약 설명서 중 첫 제품의, 질문에 맞는 항목만 AI에게 넘긴다. 물은 항목이 없으면 없다고 적는다."""
    label = labels[0]
    body_lines, shown = _section_lines(label.section, question)
    lines = [f"[{label.source}] {label.product_name} ({label.company_name})", *body_lines]
    if narcotic := narcotic_label(label.narcotic):
        # 식약처 허가정보의 마약류 구분 — 어떻게 말할지(의존성·같이 먹을 때 위험)는 AI가 판단한다
        lines.insert(1, f"- 마약류 구분: {narcotic} (식약처 허가정보)")
    if label.ingredients:
        lines.insert(1, f"- 성분: {', '.join(label.ingredients)}")  # 허가정보·DUR만 (e약은요에는 성분 칸이 없음)
    if len(labels) > 1:
        lines.append(f"- {OTHER_PRODUCTS}: {', '.join(lb.product_name + (f' (허가 {lb.cancelled})' if lb.cancelled else '') for lb in labels[1:])}")
    sources = [LabelSource(product_name=label.product_name, section_type=t, source=label.source, url=label.url) for t in shown]
    notices = (cancelled_note(label.product_name, label.cancelled, label.cancelled_date),) if label.cancelled else ()
    return ToolResult("\n".join(lines), label_sources=sources, prescription=label.prescription, notices=notices)


# 약 이름이 아닌 음식 낱말(rules/chat_guard). 식약처 약 이름 검색에 넣지 않는다
# (실측: '타이레놀 콜라'에서 타이레놀 조회가 비자 '콜라'로 콜라잘캡슐을 찾아 그 설명서로 답함)


def lookup_drug_label(ctx: ToolContext) -> ToolResult:
    """식약처 약 설명서 (의약품 제품 허가정보 → DUR → e약은요). 부작용·상호작용까지 있는 공식 자료."""
    query = " ".join(w for w in ctx.search_text.split() if re.sub(r"(이랑|랑|하고|와|과|은|는|이|가|을|를|도)$", "", w) not in FOOD_WORDS)
    question = ctx.last_question or ctx.asked
    found = ctx.label.lookup(query, need=_needed_topics(question)) if query else []
    labels = [lb for lb in found if not is_other_drug(ctx, lb.product_name)]
    ctx.found_labels.extend(labels)
    return _label_result(labels, question) if labels else ToolResult("", lookup_failed=getattr(found, "failed", False))


# 백과사전 제목이 제품 이름인지 ('알비스톨정 5mg(…) - 네이버 지식백과')
_PRODUCT_TITLE = re.compile(r"[가-힣A-Za-z\-]+?(?:정|캡슐|시럽|과립|액)(?=[\s\d(]|$)")


def search_encyclopedia(ctx: ToolContext) -> ToolResult:
    """백과사전(네이버 지식백과·위키백과·자체 SearXNG) 검색 — MCP 서버. 확인되지 않은 정보로 취급한다."""
    results = [
        r for r in ctx.web.search(ctx.search_text, ctx.web_max_results)
        # 제품 글이면 질문한 약인지 본다 ('알비스' → '알비스톨정 5mg …' 글은 쓰지 않는다)
        if not ((m := _PRODUCT_TITLE.match(r.title)) and is_other_drug(ctx, m.group()))
    ]
    text = "\n".join(f"- {r.title}: {r.snippet}" for r in results)
    return ToolResult(text, web_sources=[WebSource(title=r.title, url=r.url) for r in results])


# 증상 카드·비교 질문 자료가 같이 쓰는 한 항목 길이 (2026-12-23 시험 — 300은 시험값)
CARD_WHOLE = 300  # 이 길이 이하면 통째로
CARD_CUT_NOTE = " (뒷부분 줄임 — 전체는 근거 카드)"


def card_section(body: str) -> str:
    """한 항목: 짧으면 통째로, 길면 번호 항목마다 앞머리만, 그래도 길면 문장 끝에서 자르고 줄였다고 적는다."""
    body = body.strip()
    if len(body) <= CARD_WHOLE:
        return body
    text = compact_items(body)
    if len(text) > CARD_WHOLE:
        text = shorten(text, CARD_WHOLE).removesuffix(" …(이하 생략)")
    return text + CARD_CUT_NOTE


# 설명서 주의사항 문장을 끝맺는 말로 가른다: 먹지 말라는 문장 / 먹기 전에 상의하라는 문장 (판단은 AI)
_CAUTION_BAN = re.compile(r"(?:복용|사용|투여|투약|섭취)하지\s*(?:마십시오|마세요|말\s*것|말\s*아야)")
_CAUTION_ASK = re.compile(r"상의(?:하십시오|하세요|할\s*것|해야)")
# 마침표 뒤 띄어쓰기가 없는 설명서도 있음 (싸이베린정 '…마십시오.이 약을…') — 숫자 속 마침표(0.5)는 나누지 않음
_SENTENCE_END = re.compile(r"\n+|(?<=[.。])\s+|(?<=[다요오]\.)(?=[^\s\d])")


def caution_fields(body: str) -> list[tuple[str, str]]:
    """주의사항에서 '먹으면 안 되는 사람' / '먹기 전에 상의할 사람' 문장만 나눠 담는다 (문장은 원문 그대로).

    한 덩어리로 넘기면 작은 모델이 '…복용하지 마십시오'와 '…15세 이하의 소아…는 상의하십시오'를 섞어
    '15세 이하는 복용하지 마세요'로 바꿔 말했음 (2026-12-23 실측 chat-1651·1706, 지시문으로는 안 고쳐짐).
    그 밖의 주의는 넣지 않음 (2026-12-24) — 증상 답은 약 여러 개를 견주는 일이라 작은 모델이 지시를 놓치고
    카드를 옮기다 끊겼음. 답에서 쓰는 칸만 남김"""
    ban, ask = [], []
    for sentence in (x.strip() for x in _SENTENCE_END.split(body)):
        if _CAUTION_BAN.search(sentence):
            ban.append(sentence)
        elif _CAUTION_ASK.search(sentence):
            ask.append(sentence)
    return [
        (f"주의사항({label})", card_section(" ".join(part)))
        for label, part in (("먹으면 안 되는 사람", ban), ("먹기 전에 상의할 사람", ask))
        if part
    ]
