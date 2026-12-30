"""다음 행동 고르기: 키워드 힌트, 요약 요청, 규칙 안전망, AI 계획(생각 스트리밍), 단계 이름 붙이기."""

import json
import re
from datetime import datetime
from collections.abc import Callable, Generator, Iterable, Iterator
from dataclasses import dataclass
from typing import TypeVar

from app.core.exceptions import error_stage
from app.providers.llm.base import ChatTurn, LLMProvider
from app.prompts.base import ChatPrompts
from app.rules.chat_guard import soften_endings
from app.rules.symptoms import capability_question, usage_question
from app.providers.web_search.text import clean_query, keywords
from app.schemas.chat import ChatEvent, ChatMessage
from app.services.chat_tools.base import loose_rules
from app.services.chat_tools import ANSWER, FOOD_WORDS, NO_TOOL, SEARCH_CHAIN, TOOLS, ToolResult, asked_topics
from app.services.chat_tools.records import _parse_dates

# 약·건강과 관련 없는 질문 — 검색 없이 정해진 안내로 답한다 (decide가 돌려주는 행동, AI에게는 보이지 않음)
OFF_TOPIC = "off_topic"

# 실험 스위치(LOOSE_RULES)는 chat_tools/base.py — 도구도 같이 읽는다

# 한 질문에 부를 수 있는 도구 수
MAX_STEPS = 4
# (실험 모드, 2026-12-18) 여러 약을 글로 물어도 코드가 약마다 나누지 않고 AI가 한 흐름에서 찾는다 — 약마다 찾을 자리를 둔다
MAX_STEPS_LOOSE = 6

# (실험 모드, 2026-12-18) 앞 답변을 다시 정리해 달라는 말('요약해 줘')은 낱말 규칙이 아니라 AI 계획이 고른다
REWRITE_ACTION = "rewrite_previous"
_QUERY_LIMIT = 40

_PLAN_SCHEMA = {
    "type": "object",
    "properties": {
        # 생각을 먼저 쓰게 해서 행동을 고르기 전에 판단하도록 한다 (출력 순서 = 속성 순서)
        "thought": {"type": "string", "maxLength": 120},
        "action": {"type": "string", "enum": [*TOOLS, ANSWER, NO_TOOL, REWRITE_ACTION]},
        "query": {"type": "string", "maxLength": _QUERY_LIMIT},
    },
    "required": ["thought", "action", "query"],
}

# '뭐야·알려줘'처럼 약 전체를 묻는 말
_OVERVIEW_WORDS = re.compile(r"뭐야|뭔가요|뭐예요|뭐에요|무슨\s*약|어떤\s*약|알려|설명|정보")


def is_overview(question: str) -> bool:
    """약 이름만 묻거나 약 전체·효능을 묻는 질문인지 (부작용 등 다른 항목을 콕 집어 물으면 아님)."""
    asked = asked_topics(question)
    if asked == ["효능"]:
        # 효능(효과)만 물어도 효능·부작용 등을 항목별로 (labels.whole_drug_question과 같은 기준)
        return True
    if asked:
        return False
    return len(question.split()) == 1 or bool(_OVERVIEW_WORDS.search(question))


def _answer_length(prompts: ChatPrompts, question: str, one_of_many: bool = False) -> str:
    if loose_rules():
        # (실험 브랜치) 목록으로 쓸지 글로 쓸지 코드가 질문을 보고 정하지 않고 AI가 정한다
        # (실측: '머리가 너무 아파 무슨 약 먹어?'의 '무슨 약'을 통째로 묻는 말로 보고 증상 질문에 목록을 시킴)
        listed = prompts.length_whole_drug or (prompts.length_overview_one if one_of_many else prompts.length_overview)
        # (2026-12-17 사용자 요청) 글 답도 markdown(굵은 글씨·'- ' 목록)으로, 쓸지는 AI가 정한다
        return (
            f"{prompts.length_markdown or prompts.length_short}. But if the user asked about one specific drug as a whole "
            f"(only its name, what it is, or what it is for — not a symptom or a single topic), write instead {listed}"
        )
    if not is_overview(question):
        return prompts.length_short
    return prompts.length_overview_one if one_of_many else prompts.length_overview


# 계획 프롬프트의 {tools} 자리: 도구 목록 + answer·none
_TOOL_LINES = (
    "".join(f"- {t.name}: {t.description}\n" for t in TOOLS.values())
    + f"- {ANSWER}: When the results under [What has been done so far] can answer the question\n"
    f"- {NO_TOOL}: Small talk or anything not about drugs or health (greetings, thanks, anime, food, weather, hobbies...) "
    "that needs no drug information (first step only)\n"
)
# (실험 모드) 앞 답변 다시 정리하기 — 실험 모드에서만 계획 목록에 보인다
_REWRITE_LINE = (
    f"- {REWRITE_ACTION}: The user asks you to redo your previous answer (shorter, simpler, as a list, a summary) "
    "and needs no new information (first step only)\n"
)

# '요약해 줘·짧게 말해 줘'처럼 앞 답변을 다시 정리해 달라는 요청. 도구는 부르지 않는다.
# AI는 정해진 칸(대표 부작용·조심할 사람)만 고르고, 규칙이 앞 답변의 같은 주제 문장에 있는 항목인지 확인한 뒤 문장을 만든다.
# 못 고르면 규칙이 앞 답변을 줄인다.
_SUMMARY_SCHEMA = {
    "type": "object",
    "properties": {
        "side_effects": {"type": "array", "items": {"type": "string", "maxLength": 20}, "maxItems": 3},
        "avoid": {"type": "array", "items": {"type": "string", "maxLength": 30}, "maxItems": 2},
    },
    "required": ["side_effects", "avoid"],
}
# '쉽게·다시 알려줘'는 요약이 아니라 다시 묻는 말일 수 있어 넣지 않는다 (요약·간략하게처럼 줄여 달라는 말만)
_REWRITE_REQUEST = re.compile(r"요약|간략|짧게|간단(?:히|하게)|한\s*줄로|줄여|핵심만|다시\s*정리|정리해")
# 요청 낱말을 뺀 뒤 남는 동사 조각 ('해서', '해줘')은 약 이름이 아니다
_VERB_PIECE = re.compile(r"(?:해|줘|요|서|게|고)$")
REWRITE_TOOL = "앞 답변 요약"
# 요약 요청에 같이 쓰는 말 — 약 이름이 아니다 ('대신 요약해줘'·'이거 요약해줘'·'위에 내용 요약해줘')
# (실측: '대신'을 앞 답변에 없는 새 약 이름으로 보고 처음부터 다시 찾아 답함)
_REWRITE_FILLER = {
    "대신", "그럼", "그냥", "다시", "한번", "한번만", "좀", "조금", "방금", "아까", "지금",
    "이거", "이것", "그거", "그것", "저거", "저것", "위", "위에", "앞", "앞에", "내용", "답변", "대답", "설명", "정보", "말",
    "각각", "둘다", "셋다", "모두", "전부", "다들", "약들", "이것들", "그것들", "모든", "전체",
}


def rewrite_target(messages: list[ChatMessage]) -> str | None:
    """마지막 질문이 앞 답변을 다시 정리해 달라는 요청이면 그 앞 답변, 아니면 None.

    '타이레놀 요약해 줘'처럼 앞 답변에 없는 약 이름이 있으면 새 질문으로 보고 찾는다.
    """
    question = messages[-1].content
    previous = next((m.content for m in reversed(messages[:-1]) if m.role == "assistant"), None)
    if not previous or not _REWRITE_REQUEST.search(question):
        return None
    rest = [
        w for w in keywords(_REWRITE_REQUEST.sub(" ", question), limit=5)
        if not _VERB_PIECE.search(w) and w not in _REWRITE_FILLER
    ]
    return previous if all(w in previous for w in rest) else None


# 약 이름이 아닌 사람·음식 낱말 ('임산부도 먹어도 돼?'·'커피는?'은 앞 질문의 약을 이어서 묻는 질문이다)
_NOT_DRUG_WORDS = {
    "임산부", "임신", "임신부", "수유", "수유부", "어린이", "아이", "아기", "노인", "고령자",
    *FOOD_WORDS,
    # 여러 약을 가리키는 말 ('각각 부작용은 뭐야?'는 앞 질문의 약들을 묻는다)
    "각각", "둘다", "셋다", "모두", "전부", "다들", "약들", "이것들", "그것들",
}

# 검색에 쓸 최근 사용자 질문 수 ("그럼 술은?" 같은 이어지는 질문도 앞 질문의 약 이름으로 찾도록)
_SEARCH_TURNS = 3

FOOD_HINT = "lookup_drug_label"
RECORDS_BY_DATE = "get_my_records"  # 실험: 내 정보 도구 하나
# 내 정보(내 약·내 기록)를 보는 도구 — 약 이름 도구가 못 찾았을 때 힌트에 있으면 이쪽으로 (아래 decide 안전망)
_RECORD_TOOLS = (RECORDS_BY_DATE,)
# 힌트 키워드 (결정하지 않고 AI에게 알려만 준다). 맞는 것을 모두 알려 준다
_KEYWORD_HINTS: tuple[tuple[str, str], ...] = (
    (r"같이|함께|병용|겹치|중복", "check_interactions"),
    # 음식 주의 데이터는 넣지 않기로 함(팀 결정) — 술·음식 질문은 식약처 설명서의 상호작용·주의사항으로 찾는다
    (r"술|음주|자몽|우유|커피|콜라|주스|녹차|음식", FOOD_HINT),
    # '지금 먹는 약은 뭐야?'처럼 '내'가 없어도 내 약을 묻는 말 (실측: 힌트가 없어 '지금'으로 우리 약·식약처·백과사전을 찾음)
    # '최근에 먹은 약'은 약을 받은 최근 날짜의 기록(1회·1일·일수까지)을 보는 게 맞다 — 내 약 목록은 오늘 먹는 약 위주
    (r"최근\s*에?\s*(?:내가\s*|제가\s*)?(먹은|먹었|받은|받았|처방|복용한)", RECORDS_BY_DATE),
    (r"내\s*약|내가\s*(먹는|먹고|먹은|먹었|복용)|복용\s*중|등록한|(지금|요즘|현재)\s*(먹는|먹고|복용)|먹고\s*있는\s*약", RECORDS_BY_DATE),
    (r"날짜|기록|내역|메모|진찰|진료|며칠|언제|기간", RECORDS_BY_DATE),
    # '4월에 받은 약'·'처방받은 약' (실측: 힌트가 없어 우리 약·식약처·백과사전을 찾고 '찾지 못했어요')
    (r"(?:받은|받았던|받았는|처방\s*받|조제\s*받)\s*약|\d{1,2}\s*월\s*(?:에|달|쯤)", RECORDS_BY_DATE),
    (r"^\s*(안녕|고마워|고맙|감사|반가|ㅎㅇ|하이|수고|잘\s*가|ㅋㅋ|ㅎㅎ)|누구(야|세요|니)\s*\??\s*$", NO_TOOL),
    # 일상 잡담 ('오늘 너 뭐했어?'를 약 이름으로 찾지 않게. '아니, 이 약 이름이 뭐야?'처럼
    # 약 질문에 딸려 오는 말과 구분되도록 둘째·셋째 묶음은 너/오늘로 시작하거나 단독 낱말만 본다)
    (r"(^|[\s.,?!])(너|넌|니|당신|자네)[\s.,?!].*(뭐해|뭐했|뭐하|뭐야|뭐니|누구야|누구니|몇\s*살)"
     r"|^(오늘|지금|요즘)\s*(너|니|당신)?\s*(뭐해|뭐했|뭐하)"
     r"|심심|날씨\s*어때|배고파|배고프|졸려($|[\s?.!])|놀자", NO_TOOL),
    # 놀이 ('끝말잇기 ㄱ?'가 약 검색 3개를 돌고 빈손으로 끝남 — 모델 판단 없이 잡담으로 답한다)
    (r"끝말잇기|가위바위보|묵찌빠", NO_TOOL),
)


# 내 정보 질문에서 약 이름이 아닌 말 ('최근에 먹은 약' → '최근', '무슨약이있어?' → '무슨약')
_RECORD_FILLER = re.compile(
    r"(?:최근|요즘|지금|현재|오늘|어제|무슨|어떤|이름|목록|날짜|언제|내|나|제|복용|처방|조제|정보|기록)?"
    r"(?:무슨|어떤|먹은|먹는|받은)?약?(?:들|이름|목록)?"
)


def _record_filler_only(text: str) -> bool:
    """검색어·질문의 낱말이 모두 내 정보 질문의 말인지 (약 이름이 없음)."""
    words = keywords(text, limit=5)
    return bool(words) and all(_RECORD_FILLER.fullmatch(w) for w in words)


def record_follow_up_hints(question: str, earlier: list[str]) -> list[str]:
    """'무슨약이있어?'처럼 약 이름 없이 이어 묻는 말이면 바로 앞 질문의 내 정보 힌트를 이어받는다.

    실측(4B): '최근에 내가 먹은 약은 뭐야?' 다음 '무슨약이있어?'에 힌트가 없어 우리 약·식약처·백과사전을 찾고
    백과사전 '어린이 감기약' 글로 답하다 숫자 검사에 막힘.
    """
    if not earlier or not _record_filler_only(question):
        return []
    return [t for t in keyword_hints(earlier[-1]) if t in _RECORD_TOOLS]


def keyword_hints(question: str) -> list[str]:
    """질문 키워드로 맞을 가능성이 높은 행동들 (순서 = 규칙 순서)."""
    hints = [tool for pattern, tool in _KEYWORD_HINTS if re.search(pattern, question)]
    # 날짜를 적었으면 그날 기록을 바로 본다 ('2026년 6월 13일에 복용한 약 목록 알려줘' — 실측: 약 이름 검색으로 감)
    if _parse_dates(question):
        hints.insert(0, RECORDS_BY_DATE)
    # '같이 먹으면 안 되는 음식'처럼 음식 낱말이 있으면 '같이'는 음식 이야기다
    if FOOD_HINT in hints and "check_interactions" in hints:
        hints.remove("check_interactions")
    return list(dict.fromkeys(hints))


@dataclass(frozen=True)
class _Step:
    action: str
    query: str
    ai_query: str  # AI가 처음 적은 검색어 (못 찾아 원래 질문으로 다시 찾았으면 query와 다르다)
    thought: str
    by_rule: bool
    result: ToolResult
    # 화면에 보일 단계 이름 (비우면 도구 이름). 음식·응급은 약을 찾지 않으므로 '질문 분류: …'로 보인다
    label: str = ""


def _search_key(query: str) -> frozenset[str] | str:
    return frozenset(keywords(query, limit=5)) or query


def _invented_query(query: str, turns: list[ChatTurn]) -> bool:
    """AI가 적은 검색어의 낱말이 대화 어디에도 없는지 (앞 3글자로 본다: '타이레놀정' ↔ '타이레놀', '타이레놀 정 500mg').

    실측: '파이썬으로 정렬 코드 짜줘'에 MedGemma 4B가 계획 프롬프트의 예시 '타이레놀'을 검색어로 적어 타이레놀 설명을 답함.
    """
    words = keywords(query, limit=5)
    said = re.sub(r"\s+", "", " ".join(t.content for t in turns))
    return bool(words) and not any(re.sub(r"\s+", "", w)[:3] in said for w in words)


# 약이 무엇인지 묻는 말 ('졸피뎀은 어떤 약이야?') — 증상에 쓸 약을 찾는 말('기운이 없어서 먹을 약 추천해줘')과 다르다
_WHAT_DRUG = re.compile(r"(?:어떤|무슨)\s*약\s*(?:이야|이에요|예요|인가|이니|이지|일까|이죠)|뭐(?:야|예요|에요|임)\s*[?？]?\s*$")


def _in_question(query: str, turns: list[ChatTurn]) -> bool:
    """AI가 적은 검색어 낱말이 마지막 질문에 그대로 있는지 ('눈이 침침' → '침침'은 있음, '졸피뎀' → '졸음'은 없음)."""
    asked = re.sub(r"\s+", "", turns[-1].content) if turns else ""
    words = [re.sub(r"\s+", "", w) for w in keywords(query, limit=5)]
    return bool(words) and any(w in asked for w in words)


def _has_result(done: list[_Step]) -> bool:
    return any(s.result.observation for s in done)


def rule_next(done: list[_Step], hints: list[str]) -> str:
    """AI 대신 규칙이 다음 행동을 정한다.

    결과가 하나라도 있으면 답하기. 첫 단계면 힌트(없으면 우리 약 검색).
    결과가 없으면 약 정보 순서(우리 데이터 → 식약처 → 백과사전)에서 아직 안 쓴 것.
    약 정보 순서로도 못 찾았으면 힌트의 특별 도구(병용·내 기록·증상) 중 안 쓴 것을 태운다.
    """
    if _has_result(done):
        return ANSWER
    if not done:
        return hints[0] if hints else SEARCH_CHAIN[0]
    used = {s.action for s in done}
    if SYMPTOM_ACTION in hints and SYMPTOM_ACTION not in used:
        return SYMPTOM_ACTION
    # 병용 규칙에서 못 찾았으면 식약처 설명서의 상호작용·주의사항을 먼저 본다 (우리 약 검색엔 병용 정보가 없음)
    if "check_interactions" in used and "lookup_drug_label" not in used:
        return "lookup_drug_label"
    nxt = next((tool for tool in SEARCH_CHAIN if tool not in used), None)
    if nxt is not None:
        return nxt
    # 약 정보 순서로도 못 찾았으면 힌트에 있던 특별 도구를 태운다 (실측: '양주랑 타이네놀 같이 먹을려고'에
    # AI 계획이 깨지자 약 정보만 돌고 '같이' 힌트의 병용 확인을 한 번도 안 씀)
    return next((t for t in hints if t in _SPECIAL_TOOLS and t not in used), ANSWER)


# 생각(thought)은 검사 없이 화면에 바로 보이므로 결론처럼 보이는 말은 내보내지 않는다
# (실측: 찾기도 전에 "정보가 없습니다. 따라서 안전하다고…")
_THOUGHT_CONCLUSION = re.compile(r"없습니다|없어요|없다\b|안전|괜찮|문제\s*없|(먹어|드셔|복용해)도\s*(됩|돼)")
_THOUGHT_LIMIT = 60


# 생각에는 '무엇을 왜 찾는지'만 보인다. 찾는다는 말이 없으면 사실을 단정한 말일 수 있다
# (실측: '프라네어캡슐은 탁센의 한 종류예요' — 틀린 말이 그대로 화면에 보임)
_THOUGHT_INTENT = re.compile(r"찾|검색|확인|알아보|살펴|조회|봐야|본다|볼게|보겠")


def _clean_thought(thought: str, action: str) -> str:
    label = TOOLS[action].label if action in TOOLS else ""
    # '탁센은 나프록센의 약칭이에요. 나프록센을 찾을게요'처럼 단정이 섞이면 찾는다는 문장만 남긴다
    thought = " ".join(x for x in re.split(r"(?<=[.?!])\s+", thought) if _THOUGHT_INTENT.search(x))
    if not thought or _THOUGHT_CONCLUSION.search(thought):
        return f"'{label}' 도구로 찾아볼게요" if label else ""
    thought = soften_endings(thought)
    return thought if len(thought) <= _THOUGHT_LIMIT else thought[: _THOUGHT_LIMIT - 1] + "…"


def _rule_query(done: list[_Step], default_query: str) -> str:
    """규칙이 정한 단계의 검색어: AI가 앞에서 적은 약 이름이 있으면 그것, 없으면 질문 문장.

    문장 전체로 찾으면 '음식' 같은 낱말 때문에 관련 없는 백과사전 글이 걸린다 (실측: '겨울철 감기에 좋은 음식').
    """
    return next((s.ai_query for s in reversed(done) if s.ai_query and s.ai_query != default_query), default_query)


def _hint_text(prompts: ChatPrompts, hints: list[str]) -> str:
    return prompts.hint.replace("{hints}", ", ".join(hints)) if hints else ""


def _done_text(done: list[_Step], limit: int, facts: str = "") -> str:
    if not done:
        return "(nothing yet)\n"
    lines = []
    for i, s in enumerate(done, 1):
        obs = s.result.observation[:limit] or "결과 없음"
        lines.append(f"{i}. {s.action}(query='{s.query}') → {obs}")
    return "\n".join(lines) + "\n" + (f"{facts}\n" if facts else "")


# 계획 JSON이 만들어지는 동안 생각(thought) 칸의 글자를 꺼낸다 (스키마 순서상 thought가 먼저 나온다)
_PARTIAL_THOUGHT = re.compile(r'"thought"\s*:\s*"((?:[^"\\]|\\.)*)(")?')


def _partial_thought(raw: str) -> tuple[str, bool] | None:
    """만들어지는 중인 JSON에서 (생각 글자, 칸이 닫혔는지). 아직 생각 칸이 없으면 None."""
    m = _PARTIAL_THOUGHT.search(raw)
    if not m:
        return None
    body = m.group(1)
    if body.endswith("\\") and not body.endswith("\\\\"):
        body = body[:-1]  # 반쯤 온 이스케이프는 다음 조각에서
    try:
        text = json.loads(f'"{body}"')
    except ValueError:
        text = body.replace('\\"', '"')
    return text, m.group(2) is not None


def _visible_thought(text: str, closed: bool) -> str | None:
    """스트리밍 중 화면에 보여도 되는 생각. 결론처럼 보이는 말이 나오면 None(더 보내지 않음).

    최종 생각은 _clean_thought가 따로 다듬는다. 여기서는 같은 규칙을 조각마다 적용한다:
    끝나지 않은 마지막 낱말은 기다리고(결론 말이 반쯤 보이지 않게), 끝난 문장 중 찾는다는 말이 없는 문장은 뺀다.
    """
    if not closed:
        text = text.rsplit(" ", 1)[0] if " " in text else ""
    text = text.strip()
    if _THOUGHT_CONCLUSION.search(text):
        return None
    parts = re.split(r"(?<=[.?!])\s+", text)
    finished, last = (parts, "") if closed else (parts[:-1], parts[-1])
    keep = [x for x in finished if _THOUGHT_INTENT.search(x)]
    shown = " ".join(keep + ([last] if last else []))
    return shown if len(shown) <= _THOUGHT_LIMIT else shown[: _THOUGHT_LIMIT - 1] + "…"


def _plan_json(raw: str) -> dict:
    try:
        parsed = json.loads(raw)
    except ValueError:
        return {}
    return parsed if isinstance(parsed, dict) else {}


_T = TypeVar("_T")


def _staged(pieces: Iterable[_T], stage: str) -> Iterator[_T]:
    """AI 스트림을 넘겨주며, 받다가 난 오류에 단계 이름을 붙인다 (예: '2단계 계획', '답변 쓰기')."""
    with error_stage(stage):
        yield from pieces


def _repair_suffix() -> str:
    """계획 JSON이 깨졌을 때 고쳐 묻는 덧붙임. 작은 모델도 지키게 세 칸과 행동 목록을 자세히 적는다."""
    actions = ", ".join([*TOOLS, ANSWER, NO_TOOL])
    return (
        "\n[Fix the format] Your previous plan had the wrong format, so it could not be used. "
        "Answer again with a single JSON object filling the three fields below. Do not write any other characters.\n"
        "- thought: what you are looking for and why, within 30 characters "
        "(예: 타이레놀 부작용을 찾으려고). "
        "Do not write conclusions like '없다', '안전하다', or '먹어도 된다'.\n"
        f"- action: copy exactly one of the following ({actions}). Do not add explanations after it.\n"
        "- query: copy the drug name exactly as it appears in the last question (empty string when there is none). "
        "Do not change or add anything."
    )


def _tool_hints(hints: list[str]) -> bool:
    """규칙 힌트 중 도구 힌트(증상·내 정보·병용·음식 등)가 있는지 (잡담 힌트는 뺌)."""
    return any(h != NO_TOOL for h in hints)


def decide(
    llm: LLMProvider,
    prompts: ChatPrompts,
    turns: list[ChatTurn],
    done: list[_Step],
    hints: list[str],
    default_query: str,
    off_topic: Callable[[], bool] | None = None,
    facts: str = "",
) -> Generator[ChatEvent, None, tuple[str, str, str, bool]]:
    """다음 행동 하나: (행동, 검색어, 생각, 규칙이 정했는지).

    facts: (실험 모드) 지금까지 한 일 아래에 덧붙일 사실 (예: 오타일 수 있는 이름의 비슷한 약 이름 후보).
    off_topic: 질문에 우리 약 이름이 없는지 (AI가 잡담(none)을 골랐을 때·지어낸 약 이름을 적었을 때만 부름).
    (2026-12-16) 약·건강과 관련 없는 질문도 정해진 안내 대신 AI가 잡담으로 답한다 — 무엇이 잡담인지는 AI가 정하고,
    규칙은 질문에 약 이름이나 규칙 힌트(증상·내 정보 등)가 있을 때만 약 정보 찾기로 되돌린다.

    계획을 받는 동안 AI의 생각을 'thought' 이벤트로 흘려 보낸다(받은 데까지의 전체 글, 바뀔 때만).
    """
    # 안전망: 도구는 AI가 고르고, 규칙은 AI가 고른 길이 막혔을 때만 나선다 (규칙이 먼저 정하지 않는다).
    # 증상 질문인데 약 이름으로 찾는 도구가 결과 없이 끝나면 다음은 증상으로 약 찾기
    # (실측: '기침이 안멈춰'에 우리 약 검색을 두 번 부르고 식약처·백과사전까지 갔다가 '찾지 못했어요')
    last = done[-1] if done else None
    if (
        not loose_rules()
        and last is not None
        and last.action in _NAME_TOOLS
        and not last.result.observation
        and SYMPTOM_ACTION in hints
        and not any(s.action == SYMPTOM_ACTION for s in done)
    ):
        return SYMPTOM_ACTION, _rule_query(done, default_query), "(규칙) 약 이름으로 못 찾아 증상으로 약 찾기", True
    # 내 약·내 기록 질문인데 약 이름 도구가 결과 없이 끝나면 힌트의 내 정보 도구로
    # (실측: '지금 먹는 약은 뭐야?'에 '지금'으로 우리 약·식약처·백과사전을 찾고 백과사전 '지금' 글로 답하다 숫자 검사에 막힘)
    if not loose_rules() and last is not None and last.action in _NAME_TOOLS and not last.result.observation:
        used = {s.action for s in done}
        record = next((t for t in hints if t in _RECORD_TOOLS and t not in used), None)
        if record is not None:
            return record, _rule_query(done, default_query), "(규칙) 약 이름으로 못 찾아 내 정보에서 찾기", True

    system = (
        # (실험 브랜치, 2026-12-17) 오늘 날짜를 알려 줘야 AI가 '작년·3년치'를 기간(2025-01-01~2025-12-31)으로 바꿔 적는다
        prompts.plan.replace(
            "{tools}", _TOOL_LINES + (_REWRITE_LINE + f"(Today is {datetime.now():%Y-%m-%d}.)\n" if loose_rules() else "")
        )
        .replace("{hint}", _hint_text(prompts, hints))
        .replace("{done}", _done_text(done, prompts.plan_observation_limit, facts))
    )
    # 계획 JSON이 깨지면 자세한 형식 지시와 함께 한 번만 고쳐 묻는다 (작은 모델은 형식을 자주 틀림).
    # 그래도 틀리면 아래 reason에서 규칙으로 진행한다.
    decision: dict = {}
    action = None
    for attempt in range(2):
        sys = system if attempt == 0 else system + _repair_suffix()
        raw, shown, stopped = "", "", False
        for piece in _staged(llm.chat_json_stream(sys, turns, _PLAN_SCHEMA), f"{len(done) + 1}단계 계획"):
            raw += piece
            if stopped:
                continue
            partial = _partial_thought(raw)
            if partial is None:
                continue
            visible = _visible_thought(*partial)
            if visible is None:
                stopped = True  # 결론 말이 나왔으면 그 뒤 생각은 보이지 않는다 (도구 단계에서 다듬은 생각으로 바뀜)
                continue
            if visible != shown:
                shown = visible
                yield ChatEvent(type="thought", text=visible)
        decision = _plan_json(raw)
        action = decision.get("action")
        if action in TOOLS or action in (ANSWER, NO_TOOL, REWRITE_ACTION):
            break
    thought = str(decision.get("thought") or "").strip()
    # 검색어에서 '상호작용' 같은 말을 떼고 약 이름만 남긴다
    raw_query = str(decision.get("query") or "").strip()
    query = clean_query(raw_query)[:_QUERY_LIMIT] or default_query
    # (2026-12-17) 내 기록 도구는 AI가 적은 날짜·기간('2025-01-01~2025-12-31')을 읽어야 하는데, 검색어 정리는 숫자를 모두 지운다
    # (실측: 기간이 빈 글자가 돼 질문 전체로 찾고 최근 기록을 보여 줌) → 내 기록 도구에는 AI 검색어를 그대로 넘긴다
    if action in _RECORD_TOOLS and raw_query:
        query = raw_query[:_QUERY_LIMIT]
    # 내 정보 질문인데 AI가 '최근에'처럼 약 이름이 아닌 말로 약 이름 도구를 고르면 힌트의 내 정보 도구로
    # (실측 LFM3: '최근에 내가 먹은 약은 뭐야?'에 '최근에'로 우리 약 검색부터 부름)
    if not loose_rules() and action in _NAME_TOOLS and _record_filler_only(query):
        used = {s.action for s in done}
        record = next((t for t in hints if t in _RECORD_TOOLS and t not in used), None)
        if record is not None:
            return record, _rule_query(done, default_query), "(규칙) 약 이름이 없는 내 정보 질문이라 내 정보에서 찾기", True
    if not loose_rules() and action in _NAME_TOOLS and _invented_query(query, turns):
        # 질문에 없는 약 이름을 지어냈으면 그 이름으로 찾지 않는다. 약 이름·힌트가 없는 질문이면 잡담으로, 아니면 원래 질문으로 찾음
        if not done and not _tool_hints(hints) and off_topic is not None and off_topic():
            return NO_TOOL, "", "(규칙) 질문에 약 이름이 없어 찾지 않고 잡담으로 답함", True
        query = default_query
    # 같은 검색인지는 검색어에서 뽑은 약 이름으로 본다 ('와파린' = '와파린 주의사항')
    previous = {(s.action, _search_key(q)) for s in done for q in (s.query, s.ai_query)}

    reason = None
    if action == REWRITE_ACTION and not loose_rules():
        reason = "AI 응답 형식이 맞지 않아 규칙으로 진행"  # 예전 규칙 모드는 요약 요청을 낱말로 따로 처리한다
    elif action not in TOOLS and action not in (ANSWER, NO_TOOL, REWRITE_ACTION):
        reason = "AI 응답 형식이 맞지 않아 규칙으로 진행"
    elif action in (NO_TOOL, REWRITE_ACTION) and done:
        action = ANSWER  # 잡담은 첫 단계에서만 — 이미 도구를 썼으면 답하기로 본다
    elif loose_rules() and action == ANSWER and not done:
        # (실험 브랜치, 2026-12-17) 도구 없이 바로 답하기를 고르면 AI가 자유롭게 답한다(잡담 답)
        # 실측: '현재시간 몇시야?'에 answer를 골라 자료 없음 → '약 정보를 찾지 못했어요' 고정 안내
        action = NO_TOOL
    elif (
        not loose_rules()
        and action == NO_TOOL
        and NO_TOOL not in hints
        # 질문에 약 이름이나 규칙 힌트가 있을 때만 되돌린다 — 없으면 AI의 잡담 판단을 그대로 따른다 ('애니 추천해줘'·'저녁 뭐 먹지?')
        and (_tool_hints(hints) or off_topic is None or not off_topic())
        and not capability_question(turns[-1].content if turns else "")
        and not usage_question(turns[-1].content if turns else "")
    ):
        # 인사·감사 표현이 없는데 잡담으로 보면 근거 없이 답하게 된다 (실측: '타이레놀 하루에 몇 개?'를 잡담으로 봄)
        # 할 수 있는 일·사용법을 묻는 말('뭘 할수있다고?'·'어떻게 등록해?')은 잡담으로 두어 약 검색으로 가지 않게 한다
        reason = "인사·감사 표현이 없어 잡담 대신 약 정보를 찾음"
    elif not loose_rules() and action == ANSWER and not _has_result(done):
        reason = "아직 찾은 자료가 없어 다음 자료를 찾음"
    elif action in TOOLS and (action, _search_key(query)) in previous:
        reason = "같은 검색을 반복해서 규칙으로 진행"
    elif action in _ONCE_TOOLS and any(s.action == action for s in done):
        # 병용·내 약·음식 도구는 검색어가 아니라 질문 전체를 보므로 다시 불러도 결과가 같다
        # (실측: '엘리퀴스랑 같이 먹으면 안되는거있어?'에 검색어만 바꿔 병용 확인을 세 번 부름)
        reason = "같은 확인을 반복해서 규칙으로 진행"

    # 증상 표현이 없는 질문에 AI가 증상으로 약 찾기를 고르고 질문에 없는 낱말로 찾으면 막는다
    # (실측 LFM3: '졸피뎀은 어떤 약이야?'에 '졸음'으로 찾아 카페인 졸음약을 소개함 — 수면제를 물었는데)
    if (
        not loose_rules()
        and reason is None
        and action == SYMPTOM_ACTION
        and SYMPTOM_ACTION not in hints
        and turns
        and _WHAT_DRUG.search(turns[-1].content)
        and not _in_question(query, turns)
    ):
        reason = "질문에 증상 표현이 없어 약 이름으로 찾음"
    # 내 정보를 이미 찾았고 약 효능·부작용 같은 항목을 묻지 않았으면 약 이름으로 더 찾지 않는다
    # (실측 LFM3: '4월 8일에 받은약은 뭐가있어?'에 내 기록을 찾은 뒤 우리 약 검색을 두 번 더 불러 섞인 자료로 답하다 약 목록이 빠짐)
    if (
        not loose_rules()
        and reason is None
        and action in _NAME_TOOLS
        and any(s.action in _RECORD_TOOLS and s.result.observation for s in done)
        and not asked_topics(turns[-1].content if turns else "")
    ):
        return ANSWER, "", "(규칙) 내 정보에서 찾아서 답함", True
    # 내 정보 질문은 백과사전으로 가지 않는다: 식약처에도 없으면 내 정보에서 가져온 것만으로 답한다
    # (백과사전 요약은 확인되지 않은 정보이고, 실측: '지금 먹는 약'에 백과사전 '지금' 글을 근거로 씀)
    if not loose_rules() and reason is None and action == ENCYCLOPEDIA and _record_question(done, hints):
        reason = "내 정보 질문이라 백과사전은 찾지 않음"
    if reason is None:
        return action, query, _clean_thought(thought, action), False
    nxt = rule_next(done, hints)
    if not loose_rules() and nxt == ENCYCLOPEDIA and _record_question(done, hints):
        nxt = ANSWER
    return nxt, _rule_query(done, default_query), f"(규칙) {reason}", True


ENCYCLOPEDIA = "search_encyclopedia"


def _record_question(done: list[_Step], hints: list[str]) -> bool:
    """내 약·내 기록을 묻는 질문인지 (내 정보 도구를 이미 썼거나 힌트에 있음)."""
    return any(s.action in _RECORD_TOOLS for s in done) or any(t in _RECORD_TOOLS for t in hints)


# 검색어와 상관없이 질문 전체로 동작하는 도구 — 한 질문에 한 번만 부른다
_ONCE_TOOLS = frozenset({"check_interactions", RECORDS_BY_DATE, "find_drugs_by_symptom"})
SYMPTOM_ACTION = "find_drugs_by_symptom"
# 약 이름으로 찾는 도구
_NAME_TOOLS = frozenset({"search_our_drugs", "lookup_drug_label", "search_encyclopedia"})
# 약 정보 순서(SEARCH_CHAIN) 바깥의 특별 도구 — 힌트에만 있을 때 폴백 끝에서 태운다
_SPECIAL_TOOLS = ("check_interactions", RECORDS_BY_DATE, SYMPTOM_ACTION)
