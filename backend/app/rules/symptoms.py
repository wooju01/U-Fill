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
        (r"머리\s*(?:가\s*)?(?:아프|아파|아픈|아플|지끈|깨질)|두통", "두통"),
        (r"생리통", "생리통"),
        (r"치통|이가\s*(?:아프|아파|아픈|아플|시려)|이빨\s*(?:이\s*)?(?:아프|아파|아픈|아플)", "치통"),
        (r"목\s*(?:이\s*)?(?:아프|아파|아픈|아플|따가|칼칼)|인후통", "인후통"),
        (r"기침", "기침"),
        (r"가래", "가래"),
        # e약은요 효능에 '콧물, 코막힘'으로 따로 적혀 있다 (예전에는 콧물도 코막힘으로 찾았음)
        (r"콧물", "콧물"),
        (r"코\s*(?:가\s*)?막|코막힘", "코막힘"),
        (r"열\s*(?:이\s*)?(?:나|있|올라)|발열|미열", "발열"),
        (r"감기", "감기"),
        (r"속\s*(?:이\s*)?쓰|속쓰림|위산", "속쓰림"),
        (r"체했|체한|소화\s*(?:가\s*)?(?:안|불량)|더부룩", "소화불량"),
        (r"배\s*(?:가\s*)?(?:아프|아파|아픈|아플)|복통", "복통"),
        (r"설사", "설사"),
        (r"변비", "변비"),
        (r"멀미", "멀미"),
        (r"어지러|어지럽|어질어질|현기증", "어지러움"),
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

# 약을 고르지 않고 상담을 안내하는 증상: 원인이 여러 가지라 증상만으로 약을 찾으면 엉뚱한 약이 나온다
# (실측: '머리가 어지러워' → e약은요 효능의 어지러움은 거의 '멀미에 의한 어지러움'이라 멀미약만 나옴)
CONSULT_ONLY: dict[str, str] = {
    "어지러움": (
        "어지러움은 빈혈·혈압·귀(전정기관)·약의 부작용 등 원인이 여러 가지라 증상만으로 약을 고르기 어려워요. "
        "멀미 때문이라면 '멀미약 뭐 있어?'처럼 물어봐 주세요.\n"
        "자주 어지럽거나 오래가면 병원에서 원인을 확인하세요. 갑자기 심하게 어지럽고 말이 어눌해지거나 "
        "한쪽 팔다리에 힘이 빠지면 바로 119에 연락하세요."
    ),
}

# 약을 찾아 달라는 말 ('무슨 약', '약 추천', '약 뭐 있어', '뭐 먹어', '두통에 필요한 약', '관련된 거 뭐 있어').
# '타이레놀 두통에 먹는 약이야?'는 걸리지 않는다
_ASK_DRUG = re.compile(
    r"(?:무슨|어떤|어느)\s*약|약\s*(?:좀\s*)?(?:추천|뭐|뭘|뭔|머|있|알려|없|사야|살까|먹어야|먹을까)|(?:뭐|뭘|머)\s*(?:먹|드시|사)"
    r"|(?:필요한|좋은|듣는|쓰는|먹는|먹을)\s*약\s*(?:[?？!.]|$|은|좀|이\s*뭐)|(?:뭐|뭐가|머가|뭘)\s*있|관련된\s*(?:거|것|약)"
)
# 증상을 묻는 말이지 약을 찾는 말이 아니다 ('두통이 뭐야?', '어지러운 이유', '왜 머리가 아파?')
_ABOUT = re.compile(r"뭐야|뭐예요|뭔가요|무엇|이란|원인|이유|왜|병원|무슨\s*과")
# 증상만 말했는지 볼 때 무시하는 말 (몸 부위·꾸밈말·요청하는 말). 이 밖의 낱말이 남으면 약 이름일 수 있어 일반 채팅으로 보낸다
# (실측: '타이레놀 먹었는데 머리 아파'는 증상으로 약 찾기가 아니다)
_BODY = r"머리|배|목|속|코|눈|이|몸|허리|어깨|다리|팔|무릎|손|발|얼굴|피부|입|귀|위|가슴|등"
_FILLER_WORD = re.compile(
    rf"^(?:(?:{_BODY})(?:가|이|는|은|를|도|쪽)?|약\S{{0,2}}|\S{{0,3}}약|뭐\S{{0,3}}|뭘|머\S{{0,2}}|무슨|어떤|있\S{{0,3}}|없\S{{0,3}}"
    r"|추천\S{0,3}|알려\S{0,2}|좀|너무|계속|자꾸|요즘|요새|오늘|어제|아까|지금|진짜|정말|많이|조금|살짝|갑자기|좀더|더"
    r"|관련\S{0,3}|필요\S{0,2}|좋은\S{0,2}|듣는|쓰는|먹\S{0,4}|드\S{0,3}|거|것|게|해\S{0,2}|하\S{0,3}|해요|요|나|내가|저|제가"
    r"|근데|그런데|그래서|때|때문에|같아\S{0,1}|같은데|ㅠ+|ㅜ+|ㅎ+|에|에는|엔)$"
)
# 증상 낱말은 없지만 몸이 불편하다는 말 → 되묻는다 ('아픈데 무슨 약 먹어?')
_VAGUE = re.compile(r"아프|아파|아픈|아플|불편|안\s*좋|증상")
# 이런 말이 있으면 증상으로 약 찾기가 아니다: 병용(같이 먹으면 안 되는 약), 내 약, 동물(수의사)
_NOT_SYMPTOM = re.compile(r"같이|함께|병용|내\s*약|복용\s*중")
# 술 이야기 ('술 마시고 잠 깨는 약') — 찾은 약 설명서의 음주 주의를 따로 알려 준다
# '술'은 낱말 앞에 올 때만 본다 — '수술·우회로술·기술'의 술이 아니게
# (실측: 크로낙정 주의사항의 '관상동맥 우회로술(CABG)'을 음주 주의 원문으로 보여 줌)
ALCOHOL_TALK = _ALCOHOL = re.compile(r"(?<![가-힣])술|술\s*(?:을|마시|먹|한\s*잔|자리|기운|김에)|음주|과음|숙취|해장")
_ALCOHOL_NOTE = re.compile(r"(?<![가-힣])술(?=[을이은과와에도\s·,)]|$)|음주|알코올|알콜")
# 설명서 문장 끝 ('…마십시오.이 약을'처럼 마침표 뒤에 띄어쓰기가 없어도 나눈다)
_LABEL_SENTENCE = re.compile(r"(?<=[.!?])(?:\s+|(?=[가-힣]))|\n+")

# 술을 마시고 아픈 데 먹는 해열진통제: 설명서마다 '매일 세 잔 이상 음주자는 상의'만 적혀 있어
# 무엇이 위험한지가 안 보인다. 해열진통제 종류별로 잘 알려진 위험을 규칙이 고정 문장으로 붙인다 (숫자·복용량 없음)
_PAIN_TERMS = frozenset({"두통", "편두통", "치통", "생리통", "근육통", "관절통", "신경통", "요통", "인후통", "통증", "발열", "열"})
ALCOHOL_PAINKILLER_NOTE = (
    "술을 마신 뒤 해열진통제를 먹으면 몸에 부담이 커질 수 있어요. 아세트아미노펜(타이레놀 등)은 간에, "
    "아스피린·이부프로펜·나프록센 같은 소염진통제는 위에 부담을 줄 수 있으니 먹기 전에 약사에게 술을 마셨다고 꼭 말하세요."
)

SYMPTOM_TOOL = "증상으로 약 찾기"

# 질문에 약을 가리키는 말이 있는지 (두통약·감기약·진통제·수면제, '약을·약이' 등). 약국·약사·약간·약속은 약이 아니다.
# 질문 정리가 'interaction + 약 종류'라고 했는데 이런 말이 없으면 약 없이 증상과 술만 물은 것이라 food로 본다 (2026-12-30)
_MEDICINE_WORD = re.compile(
    r"약(?!국|사|간|속|하|점|자|해|혼|관)|(?:진통|해열|수면|소화|지사|안정|항생|소염|제산|이뇨|변비|소독|영양)제"
)


def mentions_medicine(text: str) -> bool:
    return bool(_MEDICINE_WORD.search(text))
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


# 부위와 증상 사이에 끼는 꾸밈말 ('배가 너무 아파요', '머리가 계속 지끈거려')
_INTENSIFIER = re.compile(r"\s*(?:너무|많이|좀|계속|자꾸|진짜|정말|살짝|조금|엄청|되게|갑자기)\s+")


def symptom_terms(text: str) -> list[str]:
    """질문 속 증상을 효능 검색 낱말로 (최대 3개, 질문에 나온 순서와 무관하게 SYMPTOMS 순서)."""
    text = _INTENSIFIER.sub(" ", text)
    return list(dict.fromkeys(term for pattern, term in SYMPTOMS if pattern.search(text)))[:SYMPTOM_TERM_MAX]


def symptom_request(text: str, clarified: bool = False) -> list[str] | None:
    """증상으로 약을 찾아 달라는 질문이면 검색 낱말들 (흐릿한 증상이면 빈 목록 → 되묻기), 아니면 None.

    clarified: 바로 앞 답이 되묻기(CLARIFY_REPLY)였다 — '머리가 지끈거려요'처럼 약 이야기 없이 증상만 말해도 찾는다.
    """
    if _NOT_SYMPTOM.search(text) or ANIMAL_WORDS.search(text) or _ABOUT.search(text):
        return None
    terms = symptom_terms(text)
    asked = clarified or bool(_ASK_DRUG.search(text)) or only_symptom(text)
    if not asked:
        return None
    if terms:
        return terms
    return [] if _VAGUE.search(text) else None


# 증상의 상태 ('심해', '나와', '생겼어')
_STATE = re.compile(r"심해\S*|심하\S*|심한|나와\S*|나요|난다|나네\S*|생겼\S*|생겨\S*|생기\S*|올라와\S*")
# 오래가는 증상 ('안 멈춰', '안 나아', '며칠째') — 약을 찾되 병원 안내를 붙인다
_LASTING = re.compile(
    r"안\s*멈\S*|멈추지\s*않\S*|안\s*그(?:쳐|치)\S*|그치지\s*않\S*|안\s*나아\S*|안\s*낫\S*|낫지\s*않\S*|오래\S*|며칠\S*|몇\s*주\S*"
)
LASTING_NOTE = "증상이 오래가거나 점점 심해지면 약으로 버티기보다 병원에서 원인을 확인하는 게 좋아요."


def only_symptom(text: str) -> bool:
    """증상 표현 말고 다른 낱말(약 이름일 수 있음)이 없는지. '머리가 어지러워', '두통에 필요한 약' → True."""
    rest = _INTENSIFIER.sub(" ", text)
    for pattern, _ in SYMPTOMS:
        # 증상 표현이 걸린 낱말은 끝까지 지운다 ('어지러워'의 '워', '쓰려'의 '려'가 남지 않게)
        rest = re.sub(f"(?:{pattern.pattern})\\S*", " ", rest)
    rest = re.sub(r"아프\S*|아파\S*|아픈\S*|아플\S*|불편\S*|안\s*좋\S*|증상\S*", " ", rest)
    # 증상이 어떤지 말하는 표현 (실측: '기침이 안멈춰'의 '안멈춰'를 약 이름일 수 있다고 보고 일반 채팅으로 보냄)
    rest = _LASTING.sub(" ", _STATE.sub(" ", rest))
    words = re.findall(r"[가-힣A-Za-z0-9]+", rest)
    return all(_FILLER_WORD.match(w) for w in words) and rest.strip() != text.strip()


def general_health_question(text: str) -> bool:
    """약 이름 없이 몸 상태·증상을 말한 질문 ('기침이 안 멈춰', '두통이 왜 생겨?').

    자료(설명서)를 못 찾았을 때 MedGemma가 자기 지식으로 일반 건강 정보를 답해도 되는 질문이다.
    약 이름일 수 있는 낱말이 남으면 아니다 — 약 정보는 근거 없이 답하지 않는다.
    """
    if _NOT_SYMPTOM.search(text) or ANIMAL_WORDS.search(text):
        return False
    if not (symptom_terms(text) or _VAGUE.search(text)):
        return False
    return only_symptom(_ABOUT.sub(" ", text))


@dataclass(frozen=True)
class SymptomDrug:
    """찾은 약 하나 (식약처 설명서에서 꺼낸 값)."""

    name: str
    efficacy: str
    cautions: str = ""  # 주의사항·상호작용 (음주 주의 확인용)


_FIRST_SENTENCE = re.compile(r"(?<=[.!?])\s+|\n+")
_PAREN = re.compile(r"\([^)]*\)")


# 번호 목록 머리 ('1. ', '1) ', '①') — 식약처 허가정보 효능은 '1. 다음 질병으로 인한 기침, 가래 …\n2. …' 모양이라
# 그대로 자르면 첫 문장이 '1.'만 남았음(2026-12-22 실측: 시네츄라시럽·에페리손 근거가 '“1.”')
_LIST_HEAD = re.compile(r"^\s*(?:\d{1,2}\s*[.)]|[\u2460-\u2473])\s*")


def _first_sentence(text: str) -> str:
    return _FIRST_SENTENCE.split(_LIST_HEAD.sub("", text.strip()), maxsplit=1)[0].strip()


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
    """효능 첫 문장에 말한 증상이 있는 약을 _rank 순서로. 같은 제품의 함량만 다른 약·성분이 같은 약·효능 문장이 똑같은 약은 하나만."""
    terms = list(found)
    pool = {d.name: d for drugs in found.values() for d in drugs}
    candidates = [d for d in pool.values() if any(_term_at(_first_sentence(d.efficacy), t) >= 0 for t in terms)]
    picked: list[SymptomDrug] = []
    names: set[str] = set()
    efficacies: set[str] = set()
    for drug in sorted(candidates, key=lambda d: _rank(d, terms)):
        base = re.split(r"\d", re.sub(r"\s", "", _PAREN.sub("", drug.name)), maxsplit=1)[0]
        efficacy = _first_sentence(drug.efficacy)
        # 제품명 괄호 속 성분이 같은 약도 하나만 (실측: 크로낙정·크록신정 둘 다 클로닉신리시네이트)
        ingredient = m.group(1) if (m := re.search(r"\((?!예시\))([^)]*)\)", drug.name)) else ""
        if base in names or efficacy in efficacies or (ingredient and ingredient in names):
            continue
        names.add(base)
        if ingredient:
            names.add(ingredient)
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
    sentences = (x.strip() for x in _LABEL_SENTENCE.split(drug.cautions))
    return next((x for x in sentences if _ALCOHOL_NOTE.search(x)), "")


def _quoted_subject(word: str) -> str:
    """따옴표 + 받침에 맞춘 주격 조사 ("'졸음'이", "'피로'가")."""
    last = word[-1]
    return f"'{word}'" + ("이" if "가" <= last <= "힣" and (ord(last) - 0xAC00) % 28 else "가")


# AI가 검색어에 적어도 증상 낱말이 아닌 말
_NOT_TERM = re.compile(r"^(?:약|약품|증상|추천|효능|효과|치료|완화|관련|필요|좋은)$")
_TERM_WORD = re.compile(r"[가-힣]{2,8}")


def symptom_phrase(query: str) -> str:
    """AI가 적은 검색어를 구절 그대로 (예: '눈의 피로'). 사전 낱말만 뽑으면 '피로'가 되어 영양제가 나온다. 쓸 수 없으면 빈 글."""
    phrase = re.sub(r"\s*약$", "", query.strip())
    return phrase if 2 <= len(phrase) <= 12 and not _NOT_TERM.match(phrase) and re.fullmatch(r"[가-힣 ]+", phrase) else ""


def symptom_query_terms(query: str, question: str) -> list[str]:
    """도구의 검색 낱말: AI가 적은 검색어를 사전으로 바꾸고, 사전에 없으면 AI가 적은 낱말을 그대로 쓴다
    (AI가 '눈이 침침해' → '눈의 피로'처럼 해석). 검색어가 비면 질문을 사전으로 본다.

    AI가 엉뚱한 낱말을 적어도 식약처 효능에 그 낱말이 적힌 약만 나온다 (지어낸 약은 나올 수 없다).
    """
    terms = symptom_terms(query)
    if not terms:
        # AI가 사전에 없는 낱말('아픔')을 적었는데 질문에 사전 낱말(인후통·발열)이 있으면 질문을 쓴다 (실측 E4B).
        # 질문에도 없으면('눈이 침침' → AI 해석 '눈의 피로') AI가 적은 낱말을 그대로 쓴다
        if symptom_terms(question):
            return symptom_terms(question)
        # 몸 부위·꾸밈말('눈이', '너무')은 증상 낱말이 아니다 (실측: '눈이 침침' → '눈이'로도 찾음)
        terms = [w for w in _TERM_WORD.findall(query) if not _NOT_TERM.match(w) and not _FILLER_WORD.match(w)][:SYMPTOM_TERM_MAX]
    return terms or symptom_terms(question)


def _found_what(where: str, section: str, terms: list[str], shown: str, matched: str) -> str:
    """'식약처 e약은요에서 효능에 '두통'이 적힌 약' / C 방식은 '…에서 효능 글이 '두통'과 잘 맞는 약'."""
    if matched == "적힌":
        return f"{where}에서 {section}에 {shown} 적힌 약"
    word = "·".join(terms)
    last = word[-1] if word else "가"
    josa = "과" if "가" <= last <= "힣" and (ord(last) - 0xAC00) % 28 else "와"
    return f"{where}에서 {section} 글이 '{word}'{josa} 잘 맞는 약"


def symptom_observation(
    terms: list[str], drugs: list[SymptomDrug], question: str, consult: list[str],
    where: str = "식약처 e약은요", section: str = "효능", matched: str = "적힌",
) -> str:
    """AI에게 넘길 도구 결과: 찾은 약과 효능 원문 (+ 술 이야기면 음주 주의 원문, 상담만 안내하는 증상의 안내).

    where·section·matched: C 방식(우리 약 데이터의 그 항목 + 리랭커)이면 '우리 약 데이터 … 맞는' 식으로 바꿔 쓴다."""
    lines: list[str] = []
    if terms:
        shown = _quoted_subject("·".join(terms))
        if drugs:
            lines.append(f"{_found_what(where, section, terms, shown, matched)} {len(drugs)}개:")
            lines += [f"- {d.name}: {efficacy_quote(d)}" for d in drugs]
        else:
            lines.append(f"{where}에서 {section}에 {shown} 적힌 약을 찾지 못함. 약 이름을 말하지 말고 약사 상담을 권한다.")
    if _ALCOHOL.search(question):
        lines += [f"- {d.name} 설명서의 음주 주의: {q}" for d in drugs if (q := alcohol_quote(d))]
    lines += consult
    return "\n".join(lines)


def symptom_evidence(
    terms: list[str], drugs: list[SymptomDrug], question: str, consult: list[str],
    where: str = "식약처 e약은요", section: str = "효능", basis: str = "", matched: str = "적힌",
    quotes: bool = True, closing: bool = True,
) -> str:
    """AI 답 아래에 규칙이 붙이는 근거: 약마다 설명서 효능 원문, 고른 기준, 음주 주의 원문, 상담만 안내하는 증상의 안내.

    AI가 약을 빠뜨리거나 효능을 바꿔 말해도 원문 근거는 그대로 보인다 (사용자 요청: 추천한 약의 근거).
    quotes=False면 원문 목록 대신 약 이름 한 줄만 — 원문은 근거 카드에서 본다 (2026-12-23 사용자 결정 B: AI 답이 약마다
    효능을 한 줄씩 쓰므로 바로 아래 원문 목록과 같은 약 5개가 두 번 보였음).
    closing=False면 끝의 정해진 안내(SYMPTOM_CONSULT: 약사 확인·병원·약 이름 물어보기)를 붙이지 않음 — 그 말은 AI가
    답 지시(symptom_rule)대로 쓴다 (2026-12-23 시험, 사용자 결정).
    """
    parts: list[str] = []
    if terms:
        shown = _quoted_subject("·".join(terms))
        if drugs:
            found = _found_what(where, section, terms, shown, matched)
            listed = (
                f"**근거** {found}이에요. 따옴표 안은 설명서 원문이고, 고르는 건 약사와 상의하세요.\n"
                + "\n".join(f"- **{d.name}** — {section} 원문: “{efficacy_quote(d)}”" for d in drugs)
                if quotes
                else f"**근거** {found}이에요: " + ", ".join(f"**{d.name}**" for d in drugs)
                + f". {section} 원문은 근거 카드를 누르면 볼 수 있어요."
            )
            parts += [
                listed,
                basis or (
                    f"**고른 기준** 효능 첫 문장에 {shown} 직접 적힌 약 중 그 증상을 위한 약을 먼저 골랐어요"
                    "(감기약처럼 여러 증상 중 하나이거나 원인이 붙은 약은 뒤로). 근거 카드를 누르면 설명서 전체를 볼 수 있어요."
                ),
            ]
        else:
            parts.append(
                f"{where}에서 {section}에 {shown} 적힌 약을 찾지 못했어요. "
                "약국에서 약사에게 증상을 말하고 상담해 보세요. 증상이 계속되거나 심해지면 병원에 가 보세요."
            )
    if drugs and _ALCOHOL.search(question):
        # 같은 주의 문장('매일 세 잔 이상 …')은 약 이름을 묶어 한 번만 보인다 (띄어쓰기만 다른 것도 같은 문장)
        grouped: dict[str, tuple[list[str], str]] = {}
        for d in drugs:
            if q := alcohol_quote(d):
                grouped.setdefault(re.sub(r"\s", "", q), ([], q))[0].append(d.name)
        note = "술을 마신 상태라면 약을 먹기 전에 약사에게 먼저 물어보세요."
        if any(t in _PAIN_TERMS for t in terms):
            note = ALCOHOL_PAINKILLER_NOTE
        if grouped:
            cited = "\n".join(f"- **{'·'.join(names)}** — 주의 원문: “{q}”" for names, q in grouped.values())
            note = f"{note}\n**설명서의 술(음주) 주의**\n{cited}"
        # 술 이야기는 근거 목록보다 먼저 보인다 (약 목록을 보고 바로 먹지 않도록)
        parts.insert(0, note)
    parts += consult
    if _LASTING.search(question):
        parts.append(LASTING_NOTE)
    if drugs and closing:
        parts.append(SYMPTOM_CONSULT)
    return "\n\n".join(parts)


# 먹으라고 권하는 말 ('A, B 등을 복용해 보세요', 'A 중 하나를 드셔 보세요') — 증상 답은 소개만 한다 (사용자 요청)
_TRY_IT = re.compile(
    r"\s*(?:중\s*(?:에서\s*)?하나를|등을|을|를)\s*(?:복용|사용|구입|구매)?\s*(?:해|하여|드셔|먹어|사용해|드시거나)?\s*"
    r"(?:보세요|보시는\s*(?:것도|걸)\s*좋아요|볼\s*수\s*있어요|드세요|복용하세요|사용하세요)"
)


# 약 이름 없이 먹으라고 권하는 문장 (실측: '약사와 상담 후 복용해 보세요.', '의사 또는 약사와 상의 후 복용하는 것이 좋습니다.')
_URGE = re.compile(
    r"(?:복용|사용|드셔|먹어)\s*(?:해\s*)?보(?:세요|시는|시길|시기)|복용하세요|드세요|드시면\s*돼요|드셔도\s*돼요"
    r"|(?:복용|사용)하(?:는\s*(?:것이|게)|시는\s*(?:것이|게))\s*좋|(?:먹|드시)는\s*(?:것이|게)\s*좋"
    r"|(?:상의|상담)\s*(?:후|하고|하신\s*뒤)\s*(?:복용|드|드셔|먹)"
)
_SENTENCE_GAP = re.compile(r"((?<=[.!?])[ \t]+|\n+)")
# 찾은 약 중 하나를 골라 주는 말 (실측: LFM3 '이 중 두통이나 열이 있는 경우 크로낙정이나 아나리바정이 좋을 것 같아요').
# 제품명과 함께 있을 때만 본다. '어떤 약이 적합한지 약사와 상담해 보세요'처럼 약사·의사에게 넘기는 문장은 그대로
_PICK = re.compile(r"좋을\s*것\s*같|(?<![는게])\s좋아요|좋습니다|추천|적합|괜찮을\s*것\s*같|나을\s*것\s*같|낫습니다|나아요")
_ASK_EXPERT = re.compile(r"약사|의사|상의|상담")


def _picks_drug(sentence: str) -> bool:
    return bool(_PICK.search(sentence) and _PRODUCT_WORD.search(sentence) and not _ASK_EXPERT.search(sentence))


def to_introduction(reply: str) -> str:
    """증상으로 찾은 약은 소개만 하고 권하지 않는다.

    'A, B 등을 복용해 보세요' → 'A, B 등이 있어요'. 약 이름 없이 권하기만 하는 문장('상담 후 복용해 보세요'),
    찾은 약 중 하나를 골라 주는 문장('크로낙정이나 아나리바정이 좋을 것 같아요')은 뺀다
    (약사·의사 확인 안내는 근거 아래에 규칙이 따로 붙인다).
    """
    reply = _TRY_IT.sub(" 등이 있어요", reply).replace("등 등이", "등이")
    parts = _SENTENCE_GAP.split(reply)
    kept = [
        parts[i] + (parts[i + 1] if i + 1 < len(parts) else "")
        for i in range(0, len(parts), 2)
        if not _URGE.search(parts[i]) and not _picks_drug(parts[i])
    ]
    return re.sub(r"\n{3,}", "\n\n", "".join(kept)).strip()


# 제품명처럼 보이는 낱말 (제형으로 끝남). 목록에 없는 약을 AI가 말하면 그 문장을 뺀다
_PRODUCT_WORD = re.compile(
    r"([가-힣A-Za-z0-9]{2,}(?:정|캡슐|시럽|액|산|과립|환|연고|크림|겔|패취|패치|좌약))"
    r"(?:은|는|이|가|을|를|도|와|과|의|에|으로|로|이나|나|만)?(?![가-힣])"
)
_SENTENCE = re.compile(r"(?<=[.!?])\s+|\n+")


def drop_unlisted_drugs(reply: str, names: list[str]) -> str:
    """찾은 약 목록에 없는 제품명이 든 문장을 뺀다 (AI가 결과 밖의 약을 권하지 않게)."""
    squashed = [re.sub(r"\s", "", n) for n in names]

    def listed(word: str) -> bool:
        return any(word in n or n.startswith(word) for n in squashed)

    # 문장과 그 뒤 구분(띄어쓰기·문단 줄바꿈)을 짝으로 두고, 빼는 문장은 구분째 뺀다 (문단이 한 줄로 붙지 않게)
    parts = re.split(r"((?<=[.!?])[ \t]+|\n+)", reply)
    out = ""
    for i in range(0, len(parts), 2):
        sentence, gap = parts[i], parts[i + 1] if i + 1 < len(parts) else ""
        if sentence.strip() and all(listed(w) for w in _PRODUCT_WORD.findall(sentence)):
            out += sentence + gap
        elif "\n" in gap and out and "\n" not in out[-2:]:
            out = out.rstrip(" \t") + gap  # 뺀 문장이 문단 끝이었으면 문단 나눔은 남긴다
    return out.strip()



# ---------- 할 수 있는 일을 묻는 질문 ('뭘 할 수 있어?', '뭘 할수있다고?') ----------
# 약 이름도 증상도 없이 서비스가 무엇을 도와주는지 묻는 말이다. 도구를 부르지 않고 정해진 안내로 답한다.
# (실측: '뭘 할수있다고?'가 약 검색으로 가서 관련 없는 약을 근거로 달고 두루뭉술하게 답함)
CAPABILITY_REPLY = (
    "U-Fill은 약 이름이나 성분을 물어보시면 효능·용법·부작용·주의사항을 설명서 기준으로 정리해 드려요. "
    "같이 먹어도 되는 약인지 확인하고, 내 약 목록과 복용 기록 조회, 약 봉투 사진으로 약 찾기, 증상에 쓰는 약 찾기도 도와드려요. "
    "동물 약은 사람 약과 달라 수의사 상담을 안내해 드려요. "
    "궁금한 약이 있으면 '○○ 효능 알려줘'처럼 물어봐 주세요."
)
# AI 비서·서비스를 가리키는 말 ('너 뭐야?'의 '너'처럼 앞뒤가 붙은 낱말과 구분되도록 앞 경계를 둔다)
_CAPABILITY_SELF = re.compile(r"(^|[\s.,?!])(너|넌|니|당신|자네|U-?Fill|유필|어시스턴트|비서|챗봇|이\s*앱|이\s*서비스)")
# 앱 자체를 가리키는 말 ('U-Fill이 뭐야?'는 정체 질문이 아니라 할 수 있는 일 안내로 답한다)
_CAPABILITY_APP = re.compile(r"U-?Fill|유필|이\s*앱|이\s*서비스")
# 할 수 있는 일을 묻는 말 ('도와줘' 단독 포함 — 약·증상 질문은 아래에서 먼저 거른다)
_CAPABILITY_VERB = re.compile(r"할\s*수\s*있|도와줘|도와줄|도울|해줄\s*수|자기\s*소개|소개해|어떻게\s*(써|사용|이용|물어)|물어봐")
# '기능'은 문장 맨 앞·서비스 지칭과 함께 있을 때만 할 수 있는 일 질문으로 본다
# ('판콜 기능이 뭐야?'처럼 약 이야기에 딸린 기능은 약 질문이다)
_CAPABILITY_FUNC = re.compile(r"기능")
_CAPABILITY_START = re.compile(r"^\s*(뭘|뭐|무엇|어떤|어떻게|도와|기능)")
# '이 약 기능 알려줘'처럼 앞 대화를 잇는 약 지칭 — 약 질문이지 할 수 있는 일 질문이 아니다
_CAPABILITY_PRONOUN = re.compile(r"^\s*(이|그|저)\s*(약|거|것|게)\b")


def capability_question(text: str) -> bool:
    """서비스가 할 수 있는 일을 묻는 질문인지. 약·증상·동물 이야기가 있으면 아니다."""
    if _CAPABILITY_PRONOUN.match(text):
        return False
    if _NOT_SYMPTOM.search(text) or ANIMAL_WORDS.search(text) or _VAGUE.search(text) or symptom_terms(text):
        return False
    if re.search(r"도와주는|도움", text):
        return False
    if _CAPABILITY_APP.search(text) and re.search(r"뭐야|뭐니|뭔데|기능|할\s*수\s*있|도와|소개", text):
        return True
    # 영어 기능 질문 ('what can you do?' — 한국어 낱말이 없어 관련 없음으로 빠지지 않게)
    if re.search(r"what\s+can\s+you\s+do|what\s+do\s+you\s+do|how\s+(do\s+i|to)\s+use\s+(you|this|the\s+app|ufill)", text, re.IGNORECASE):
        return True
    has_verb = bool(_CAPABILITY_VERB.search(text))
    has_func = bool(_CAPABILITY_FUNC.search(text)) and bool(
        re.match(r"^\s*(기능|뭘|뭐|무엇|어떤|어떻게)", text)
        or _CAPABILITY_SELF.search(text)
        or _CAPABILITY_APP.search(text)
    )
    if _CAPABILITY_SELF.search(text):
        return bool(has_verb or has_func or re.search(r"뭐하는|몇\s*살", text))
    return bool(_CAPABILITY_START.match(text) and (has_verb or has_func))
# 앱 사용법을 묻는 질문 ('어떻게 등록해?') — 약 질문이 아니라 서비스 기능 쓰는 법을 묻는 말이다.
# 약 이름이 있어도 사용법 안내가 답이다 ('타이레놀 어떻게 등록해?'도 등록 방법이 답 — 약 검색으로 가면 사용법을 놓친다).
# '어떻게 먹어?'처럼 먹는 법(약 용법)을 묻는 말은 약 질문이라 걸리지 않는다.
_USAGE_VERB = re.compile(r"등록|추가|넣기|넣어|올리기|올려")
_USAGE_HOW = re.compile(r"어떻게|어떡해|방법|어디서|어디에")
# 영어 사용법 질문 ('how to add my pill?' — 한국어 낱말이 없어 관련 없음으로 빠지지 않게)
_USAGE_VERB_EN = re.compile(r"add|register|registration|save|upload|enroll", re.IGNORECASE)
_USAGE_HOW_EN = re.compile(r"how\s+(to|do\s+i|can\s+i)|where\s+(do\s+i|can\s+i|to)", re.IGNORECASE)


def usage_question(text: str) -> bool:
    """앱 기능 쓰는 법을 묻는 질문인지. 약·증상·동물 이야기가 있으면 아니다."""
    if _CAPABILITY_PRONOUN.match(text):
        return False
    # '내 약'은 빼지 않는다 ('내 약 어떻게 등록해?'도 사용법 질문이다)
    if ANIMAL_WORDS.search(text) or _VAGUE.search(text) or symptom_terms(text):
        return False
    if _USAGE_HOW_EN.search(text) and _USAGE_VERB_EN.search(text):
        return True
    return bool(_USAGE_VERB.search(text) and _USAGE_HOW.search(text))


# AI가 '관련 없음(none)'으로 봤고, 아래 낱말이 하나도 없고, 우리 약 DB에도 그 이름의 약이 없을 때만 검색 없이 안내한다.
# 낱말 목록은 넉넉하게 잡는다 — 걸리면 예전처럼 약 정보를 찾을 뿐이라 틀려도 안전한 쪽
# (실측: '이번 대통령 선거 누구 뽑아야 돼?'에 AI는 관련 없다고 봤는데 규칙이 약 검색으로 돌려 우리 약·식약처·백과사전('선거')까지 찾음)
_HEALTH_WORDS = re.compile(
    r"약|먹|마시|마셔|복용|부작용|효능|효과|용법|용량|처방|병원|의사|약사|진료|진단|증상|통증|열|기침|감기|"
    r"임신|임산|수유|알레르기|건강|몸|병|치료|수술|주사|혈압|혈당|당뇨|영양|비타민|피|잠|수면|다이어트|살|"
    r"술|음식|성분|캡슐|정제|시럽|연고|파스|안약|백신|접종|검사|흡연|담배|운동|스트레스|우울|불안"
)
# 앞 대화를 잇는 말 ('그럼 어떻게 해야 돼?') — 앞 답변이 약 이야기였을 수 있다
_FOLLOW_UP = re.compile(r"그럼|그러면|그거|그건|그게|그걸|이거|이건|이게|이걸|그\s*약|아까|위에|방금|그래서|왜|어떻게|어때|다시")
OFF_TOPIC_REPLY = (
    "U-Fill은 약과 건강 정보만 도와드릴 수 있어요. "
    "약 이름을 물으신 거라면 '○○ 효능 알려줘'처럼 다시 물어봐 주세요. 몸 상태를 말씀해 주셔도 찾아 드릴게요."
)


def off_topic_question(text: str, first: bool) -> bool:
    """약·건강 낱말이 하나도 없는 질문 (규칙의 1차 판단 — AI 판단·우리 약 DB 확인과 함께 쓴다).

    first: 대화의 첫 질문인지. 이어지는 질문이면 '그럼·왜' 같은 잇는 말이 있을 때 아니라고 본다.
    """
    if _HEALTH_WORDS.search(text) or ANIMAL_WORDS.search(text) or _VAGUE.search(text) or symptom_terms(text):
        return False
    return first or not _FOLLOW_UP.search(text)


# 진료정보(심평원 PDF)를 내 정보에 넣고 싶다는 요청: 채팅에서 가져오지 않고 가져오기 화면으로 안내한다.
# 파일 비밀번호(생년월일)는 브라우저에서만 쓰고 민감정보 동의도 사용자가 직접 해야 해서 AI가 대신할 수 없다.
RECORD_IMPORT_REPLY = (
    "약이나 진료 기록은 채팅이 아니라 '내 정보' 화면에서 넣을 수 있어요. "
    "약을 직접 적으려면 '내 정보', 심평원 '내 진료정보 열람' PDF를 넣으려면 '진료정보 가져오기'를 눌러 주세요. "
    "PDF 파일과 생년월일은 브라우저에서만 쓰고 서버로 보내지 않아요.\n\n"
    "넣은 뒤에는 채팅에서 '내 약 알려줘', '최근에 받은 약은 언제 받았어?'처럼 물어보시면 돼요."
)
# 무엇을 넣는지: 진료·처방 기록, 심평원, PDF
_RECORD_SOURCE = re.compile(
    r"진료\s*(?:정보|기록|내역)|기본\s*진료|처방\s*(?:조제|기록|내역)|투약\s*(?:기록|내역)|심평원|심사평가원|pdf",
    re.IGNORECASE,
)
# 넣는 말 ('저장된·등록된'처럼 이미 된 것은 뺌)
_PUT_IN = r"넣(?:고|을|어|으|는)|저장\s*(?:하|해|할)|올리|올려|올릴|등록\s*(?:하|해|할)|추가\s*(?:하|해|할)"
_RECORD_PUT = re.compile(_PUT_IN)
_RECORD_FETCH = re.compile(r"가져\s*(?:오|와|올)|불러\s*(?:오|와|올)")
# 내 정보'에' 넣는다 — '내 정보에 있는 약'처럼 읽는 질문은 넣는 말이 없어 걸리지 않는다
_MY_INFO_PUT = re.compile(r"내\s*정보\s*(?:에|로)\s*(?:\S+\s*)?(?:" + _PUT_IN + ")")
# 이미 넣은 기록을 묻는 말 ('진료 기록 가져와서 언제 갔는지 알려줘')
_RECORD_ASK = re.compile(r"알려|보여|언제|무슨|뭐|어떤|있어|있나|확인")


def wants_record_import(text: str) -> bool:
    """진료정보를 내 정보에 넣고 싶다는 요청이면 True. 기록 내용을 묻는 질문은 False (내 기록 도구가 답함)."""
    if _MY_INFO_PUT.search(text):
        return True
    if not _RECORD_SOURCE.search(text):
        return False
    if _RECORD_PUT.search(text):
        return True
    return bool(_RECORD_FETCH.search(text)) and not _RECORD_ASK.search(text)


_KEYWORD_SPLIT = re.compile(r"[,\s·/]+")


def keyword_excerpts(text: str, keywords: str, width: int = 30, limit: int = 2) -> list[str]:
    """설명서 글에서 찾을 말(AI가 질문 정리로 정한 낱말)이 나온 곳만 앞뒤 width글자씩 원문 그대로 (최대 limit곳).

    부작용·주의사항 질문에 약마다 글 전체를 넘기면 AI가 수십 개 부작용 목록을 통째로 옮기다 답 한도에서 끊겼음
    (2026-12-23 실측 chat-1356 '콧물약 먹으면 졸려?'). 무엇을 찾을지는 AI가 정하고 코드는 그 말이 있는 곳만 잘라 준다.
    없으면 빈 목록."""
    words = [w for w in _KEYWORD_SPLIT.split(keywords) if len(w) >= 2]
    spans: list[tuple[int, int]] = []
    for word in words:
        for m in re.finditer(re.escape(word), text):
            start, end = max(0, m.start() - width), min(len(text), m.end() + width)
            if spans and start <= spans[-1][1]:
                continue
            spans.append((start, end))
            if len(spans) >= limit:
                break
        if len(spans) >= limit:
            break
    spans.sort()
    return [
        ("…" if s > 0 else "") + " ".join(text[s:e].split()) + ("…" if e < len(text) else "")
        for s, e in spans
    ]
