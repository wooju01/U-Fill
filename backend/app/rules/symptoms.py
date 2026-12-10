"""증상으로 약 찾기 (F07 AI 채팅): '술 마시고 잠 깨는 약 뭐 있어?', '머리 아픈데 무슨 약 먹어?'.

질문의 말을 식약처 e약은요 효능 문장에 쓰이는 낱말('졸음', '두통')로 바꾸고, 찾은 약을 규칙이 정리한다.
AI(4B)에게 맡기지 않는 이유: 어떤 약을 권할지는 의료 판단이라, 설명서 효능에 그 낱말이 적힌 약만 그대로 보여 주고
고르는 건 약사·의사에게 맡긴다. 복용량은 말하지 않는다.
"""

import re
from dataclasses import dataclass

from app.rules.chat_guard import ANIMAL_WORDS

# (질문 표현, e약은요 효능 검색 낱말). 앞에서부터 맞는 것을 쓴다.
# '술 마시고'는 상황이지 증상이 아니라 넣지 않는다 ('술 마시고 잠 깨는 약'은 졸음 약을 묻는다)
SYMPTOMS: tuple[tuple[re.Pattern[str], str], ...] = tuple(
    (re.compile(pattern), term)
    for pattern, term in (
        (r"잠\s*(?:좀\s*)?(?:을\s*)?깨|졸려|졸음|졸리|잠\s*쫓", "졸음"),
        (r"잠이\s*안\s*(?:와|오)|잠을?\s*못\s*자|불면", "불면"),
        (r"숙취|해장|과음", "숙취"),
        (r"머리\s*(?:가\s*)?(?:아프|아파|아픈|지끈|깨질)|두통", "두통"),
        (r"생리통", "생리통"),
        (r"치통|이가\s*(?:아프|아파|아픈|시려)|이빨\s*(?:이\s*)?(?:아프|아파|아픈)", "치통"),
        (r"목\s*(?:이\s*)?(?:아프|아파|아픈|따가|칼칼)|인후통", "인후통"),
        (r"기침", "기침"),
        (r"가래", "가래"),
        (r"콧물|코\s*(?:가\s*)?막|코막힘", "코막힘"),
        (r"열\s*(?:이\s*)?(?:나|있|올라)|발열|미열", "발열"),
        (r"감기", "감기"),
        (r"속\s*(?:이\s*)?쓰|속쓰림|위산", "속쓰림"),
        (r"체했|체한|소화\s*(?:가\s*)?(?:안|불량)|더부룩", "소화불량"),
        (r"배\s*(?:가\s*)?(?:아프|아파|아픈)|복통", "복통"),
        (r"설사", "설사"),
        (r"변비", "변비"),
        (r"멀미", "멀미"),
        (r"근육통|몸살|삐었|타박상|결림", "근육통"),
        (r"가려|가렵|두드러기|벌레\s*물", "가려움"),
        (r"피곤|피로", "피로"),
        (r"입\s*냄새|구취", "구취"),
        (r"구내염|입\s*(?:안|속)?\s*(?:이\s*)?헐", "구내염"),
        (r"여드름", "여드름"),
        (r"무좀", "무좀"),
        (r"화상", "화상"),
    )
)
SYMPTOM_TERM_MAX = 3

# 약을 찾아 달라는 말 ('무슨 약', '약 추천', '약 뭐 있어', '뭐 먹어'). '타이레놀 두통에 먹는 약이야?'는 걸리지 않는다
_ASK_DRUG = re.compile(
    r"(?:무슨|어떤|어느)\s*약|약\s*(?:좀\s*)?(?:추천|뭐|뭘|뭔|머|있|알려|없|사야|살까|먹어야|먹을까)|(?:뭐|뭘|머)\s*(?:먹|드시|사)"
)
# 증상 낱말은 없지만 몸이 불편하다는 말 → 되묻는다 ('아픈데 무슨 약 먹어?')
_VAGUE = re.compile(r"아프|아파|아픈|불편|안\s*좋|증상")
# 이런 말이 있으면 증상으로 약 찾기가 아니다: 병용(같이 먹으면 안 되는 약), 내 약, 동물(수의사)
_NOT_SYMPTOM = re.compile(r"같이|함께|병용|내\s*약|복용\s*중")
# 술 이야기 ('술 마시고 잠 깨는 약') — 찾은 약 설명서의 음주 주의를 따로 알려 준다
ALCOHOL_TALK = _ALCOHOL = re.compile(r"술|음주|과음|숙취|해장")
_ALCOHOL_NOTE = re.compile(r"술|음주|알코올|알콜")

SYMPTOM_TOOL = "증상으로 약 찾기"
SYMPTOM_PICK = 5

CLARIFY_REPLY = (
    "어디가 어떻게 불편한지 조금 더 알려 주세요.\n"
    "예를 들어 '머리가 지끈거려요', '속이 쓰려요', '콧물이 나요'처럼 말해 주시면 그 증상에 쓰는 약을 찾아볼게요."
)
SYMPTOM_CONSULT = (
    "어떤 약이 맞는지, 지금 드시는 약과 같이 먹어도 되는지는 약사나 의사에게 꼭 확인하세요. "
    "증상이 계속되거나 심해지면 병원에 가 보세요.\n"
    "궁금한 약 이름을 물어보시면 효능·용법·주의사항을 정리해 드릴게요."
)


def symptom_terms(text: str) -> list[str]:
    """질문 속 증상을 효능 검색 낱말로 (최대 3개, 질문에 나온 순서와 무관하게 SYMPTOMS 순서)."""
    return list(dict.fromkeys(term for pattern, term in SYMPTOMS if pattern.search(text)))[:SYMPTOM_TERM_MAX]


def symptom_request(text: str, clarified: bool = False) -> list[str] | None:
    """증상으로 약을 찾아 달라는 질문이면 검색 낱말들 (흐릿한 증상이면 빈 목록 → 되묻기), 아니면 None.

    clarified: 바로 앞 답이 되묻기(CLARIFY_REPLY)였다 — '머리가 지끈거려요'처럼 약 이야기 없이 증상만 말해도 찾는다.
    """
    if _NOT_SYMPTOM.search(text) or ANIMAL_WORDS.search(text):
        return None
    if clarified and (terms := symptom_terms(text)):
        return terms
    if not _ASK_DRUG.search(text):
        return None
    terms = symptom_terms(text)
    if terms:
        return terms
    return [] if _VAGUE.search(text) else None


@dataclass(frozen=True)
class SymptomDrug:
    """찾은 약 하나 (식약처 설명서에서 꺼낸 값)."""

    name: str
    efficacy: str
    cautions: str = ""  # 주의사항·상호작용 (음주 주의 확인용)


_FIRST_SENTENCE = re.compile(r"(?<=[.!?])\s+|\n+")
_PAREN = re.compile(r"\([^)]*\)")


def _first_sentence(text: str) -> str:
    return _FIRST_SENTENCE.split(text.strip(), maxsplit=1)[0].strip()


# 낱말 앞에 원인이 붙음 ('멀미에 의한 어지러움·구토·두통') — 그 증상 자체에 쓰는 약이 아니다
_CAUSED = re.compile(r"(?:에\s*의한|로\s*인한|에\s*따른)")


def _term_at(text: str, term: str) -> int:
    """낱말이 증상 이름으로 나오는 위치. '발열성 소모성 질환'처럼 뒤에 '성'이 붙은 꾸밈말은 아니다. 없으면 -1."""
    m = re.search(re.escape(term) + r"(?!성)", text)
    return m.start() if m else -1


def _rank(drug: SymptomDrug, terms: list[str]) -> tuple[int, bool, bool, int, int]:
    """그 증상에 맞춘 약을 먼저: 말한 증상을 많이 덮는 약 → 괄호 속(감기의 여러 증상(…두통…))·원인이 붙은 것('멀미에 의한
    …두통')은 뒤로 → 나열이 짧은 약 → 낱말이 앞에 나오는 약.

    실측('두통'): 앞 30건에서 나열 개수로만 고르자 멀미약·종합감기약이 먼저 나옴. '목 아프고 열나는데'에 영양제('발열성 소모성 질환').
    """
    first = _first_sentence(drug.efficacy)
    positions = [p for term in terms if (p := _term_at(first, term)) >= 0]
    position = min(positions)
    before = first[:position]
    in_paren = before.count("(") > before.count(")")
    return -len(positions), in_paren, bool(_CAUSED.search(before)), len(re.findall(r"[,·ㆍ]", first)), position


def pick_drugs(found: dict[str, list[SymptomDrug]], limit: int = SYMPTOM_PICK) -> list[SymptomDrug]:
    """효능 첫 문장에 말한 증상이 있는 약을 _rank 순서로. 같은 제품의 함량만 다른 약·효능 문장이 똑같은 약은 하나만."""
    terms = list(found)
    pool = {d.name: d for drugs in found.values() for d in drugs}
    candidates = [d for d in pool.values() if any(_term_at(_first_sentence(d.efficacy), t) >= 0 for t in terms)]
    picked: list[SymptomDrug] = []
    names: set[str] = set()
    efficacies: set[str] = set()
    for drug in sorted(candidates, key=lambda d: _rank(d, terms)):
        base = re.split(r"\d", re.sub(r"\s", "", _PAREN.sub("", drug.name)), maxsplit=1)[0]
        efficacy = _first_sentence(drug.efficacy)
        if base in names or efficacy in efficacies:
            continue
        names.add(base)
        efficacies.add(efficacy)
        picked.append(drug)
        if len(picked) >= limit:
            break
    return picked


def efficacy_quote(drug: SymptomDrug) -> str:
    """근거: 설명서 효능 첫 문장 원문 (바꾸거나 줄이지 않는다)."""
    return _first_sentence(drug.efficacy)


def alcohol_quote(drug: SymptomDrug) -> str:
    """근거: 설명서 주의사항·상호작용에서 술(음주) 이야기가 있는 첫 문장 원문. 없으면 빈 글."""
    sentences = (x.strip() for x in re.split(r"(?<=[.!?])\s+|\n+", drug.cautions))
    return next((x for x in sentences if _ALCOHOL_NOTE.search(x)), "")


def _quoted_subject(word: str) -> str:
    """따옴표 + 받침에 맞춘 주격 조사 ("'졸음'이", "'피로'가")."""
    last = word[-1]
    return f"'{word}'" + ("이" if "가" <= last <= "힣" and (ord(last) - 0xAC00) % 28 else "가")


def compose_symptom_reply(terms: list[str], drugs: list[SymptomDrug], question: str) -> str:
    """찾은 약 목록 + 음주 주의 + 상담 안내. 약을 못 찾았으면 약사 상담 안내."""
    shown = _quoted_subject("·".join(terms))
    if not drugs:
        return (
            f"식약처 e약은요에서 효능에 {shown} 적힌 약을 찾지 못했어요.\n\n"
            "약국에서 약사에게 증상을 말하고 상담해 보세요. 증상이 계속되거나 심해지면 병원에 가 보세요."
        )
    parts = [
        f"식약처 e약은요에서 효능에 {shown} 적힌 약이에요. 따옴표 안은 설명서 원문이고, 고르는 건 약사와 상의하세요.",
        "\n".join(f"{d.name}\n  효능 원문: “{efficacy_quote(d)}”" for d in drugs),
        f"고른 기준: 효능 첫 문장에 {shown} 직접 적힌 약 중에서, 말씀하신 증상을 많이 포함하고 그 증상에 맞춘 약"
        "(감기약처럼 여러 증상 중 하나로 적히거나 '멀미에 의한'처럼 원인이 붙은 약은 뒤로)을 먼저 골랐어요. "
        "아래 근거 카드를 누르면 의약품안전나라에서 설명서 전체를 볼 수 있어요.",
    ]
    if _ALCOHOL.search(question):
        quotes = [(d.name, q) for d in drugs if (q := alcohol_quote(d))]
        note = "술을 마신 상태라면 약을 먹기 전에 약사에게 먼저 물어보세요."
        if quotes:
            cited = "\n".join(f"{name}\n  주의 원문: “{q}”" for name, q in quotes)
            note = f"설명서에 술(음주) 이야기가 있는 약이에요.\n{cited}\n{note}"
        parts.append(note)
    parts.append(SYMPTOM_CONSULT)
    return "\n\n".join(parts)
