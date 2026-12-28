"""항목별 정리의 칸 검사: 칸마다 근거 확인, 잘린 칸 잇기, 사람·용법·낱말 칸 다듬기."""

import re

from app.rules.chat_guard.text import _has_batchim
from app.rules.chat_guard.safety import (
    _DOSE_AMOUNT,
    _SENTENCE_GAP,
    has_overconfident_claim,
    is_dose_advice,
    ungrounded_numbers,
)
from app.rules.chat_guard.tone import soften_endings
from app.rules.chat_guard.lists import _NO_SPACE
from app.rules.chat_guard.audience import no_self_stop
from app.rules.chat_guard.patient import to_patient_voice


# ---------- 약을 통째로 물은 답변: 항목별 정리 ----------
# '프라네어캡슐'처럼 약 이름만 물으면 효능·용법·먹으면 안 되는 사람·부작용 등을 한 줄씩 보여 준다.
# 4B는 칸만 채우고(JSON), 규칙이 칸마다 근거에 있는지 확인한 뒤 줄을 만든다 (글로 쓰게 하면 두 문장으로 끝남 — 실측).
OVERVIEW_LABELS = {
    "efficacy": "효능",
    "usage": "용법",
    "avoid": "먹으면 안 되는 사람",
    "caution": "조심할 사람",
    "common_side_effects": "흔한 부작용",
    "serious_side_effects": "드물지만 심한 부작용",
    "key_points": "꼭 알아 둘 것",
    "interactions": "같이 먹을 때 주의",
    "special": "임부·어린이·고령자",
}
# 줄 묶음 (묶음 사이는 빈 줄)
_OVERVIEW_GROUPS = (
    ("efficacy", "usage"),
    ("avoid", "caution"),
    ("common_side_effects", "serious_side_effects"),
    ("key_points", "interactions", "special"),
)
# '- **효능**: …'(지금) 과 '효능: …'(예전에 저장된 답) 둘 다 읽는다
OVERVIEW_LINE = re.compile(r"^(?:- )?(?:\*\*)?(" + "|".join(OVERVIEW_LABELS.values()) + r")(?:\*\*)?: (.+)$", re.MULTILINE)
# 심한 부작용 뒤 안내. 전문의약품도 같은 말 (쇼크 옆에 '임의로 끊지 말고'는 어색하고, 알리라는 뜻은 같음)
SERIOUS_NOTE = "이런 증상이 나타나면 바로 의사나 약사에게 알리세요."
USAGE_NOTE = "실제 복용량은 처방이나 의사·약사 안내를 따르세요."
OVERVIEW_MIN_LINES = 2

_PHRASE_WORD = re.compile(r"[가-힣A-Za-z0-9]{2,}")
_WORD_ENDING = re.compile(r"(?:에게는|에게|에서|으로|이나|하는|되는|있는|이|가|은|는|을|를|에|의|과|와|로|나|도|한|된|인)$")
_GENERIC_WORDS = {"사람", "환자", "경우", "있어요", "있는", "있다", "있으니", "같은", "때문", "이약", "약을", "약이"}
_PHRASE_GROUNDED = 0.4


def _plain(text: str) -> str:
    return _NO_SPACE.sub("", text)


def _grounded_term(term: str, plain_context: str) -> bool:
    """짧은 낱말(증상·효능 이름)은 근거에 글자 그대로 있어야 한다 (띄어쓰기는 무시)."""
    return len(term) >= 2 and _plain(term) in plain_context


def _grounded_phrase(phrase: str, plain_context: str) -> bool:
    """AI가 쉽게 바꿔 쓴 문장은 낱말의 40% 이상이 근거에 있어야 한다 (지어낸 내용은 거의 겹치지 않음)."""
    words = [_WORD_ENDING.sub("", w) for w in _PHRASE_WORD.findall(phrase)]
    words = [w for w in words if len(w) >= 2 and w not in _GENERIC_WORDS]
    if not words:
        return False
    return sum(w in plain_context for w in words) >= max(1, round(len(words) * _PHRASE_GROUNDED + 0.49))


# 설명서의 '~다' 끝맺음을 해요체로 ('확립되어 있지 않다' → '확립되어 있지 않아요')
_PLAIN_ENDINGS = (
    (re.compile(r"않다$"), "않아요"),
    (re.compile(r"있다$"), "있어요"),
    (re.compile(r"없다$"), "없어요"),
    (re.compile(r"된다$"), "돼요"),
    (re.compile(r"한다$"), "해요"),
    (re.compile(r"([가-힣])이다$"), r"\1이에요"),
)
# 문장 끝 괄호 덧말 ('(사용경험이 많지 않다.)')
_TAIL_NOTE = re.compile(r"\s*\([^()]*\)\s*$")


def _to_haeyo(text: str) -> str:
    text = _TAIL_NOTE.sub("", text.strip()).rstrip(" .")
    for pattern, repl in _PLAIN_ENDINGS:
        text = pattern.sub(repl, text)
    return soften_endings(text + ".")


def _safe_sentence(text: str, context: str, prescription: bool) -> str | None:
    """사용자에게 보여도 되는 문장으로 바꾼다. 의사용·단정·복용량 권유·근거 없는 숫자, 끝맺지 못한 조각이면 None.

    실측: 칸 길이에 걸려 '…스테로이드제를.'처럼 잘리거나 'CYP3A4를 저해하는 약물.' 같은 조각을 그대로 옮김.
    """
    text = to_patient_voice(_to_haeyo(text))
    if text is None or not text.endswith("요."):
        return None
    if has_overconfident_claim(text) or is_dose_advice(text) or ungrounded_numbers(text, context):
        return None
    return no_self_stop(text) if prescription else text


# 잘린 칸을 이어 붙일 때 멈추는 곳: 줄바꿈·쉼표·마침표(숫자 사이 제외)·말줄임표·세미콜론
_CUT_STOP = re.compile(r"\n|,|;|…|\.(?!\d)")
# 용법은 쉼표에서 멈추면 '…투여하며'처럼 문장 중간에서 끝나서 문장 끝까지 잇는다
_SENTENCE_STOP = re.compile(r"\n|…|\.(?!\d)")


def _complete_cut(
    item: str, context: str, max_len: int, limit: int, stop_at: re.Pattern[str] = _CUT_STOP
) -> tuple[str, bool]:
    """칸 길이(max_len)를 다 채운 칸은 설명서에서 같은 글을 찾아 끊긴 곳부터 쉼표·마침표·줄바꿈까지 이어 붙인다.

    JSON 스키마의 maxLength는 글자 수가 차면 낱말 중간에서도 끊는다 (실측: 자렐토 '…전신 색전증의 위', 원문 '…위험 감소').
    원문에서 못 찾거나 이어 붙인 글이 limit보다 길면 그대로 둔다 (뒤의 잘린 칸 규칙이 뺀다).
    AI가 띄어쓰기를 지우기도 해서('등의임' ← '등의 임상적') 띄어쓰기는 무시하고 찾는다.
    돌려주는 값: (글, 아직 잘린 채인지). 문장 끝(마침표)까지 이었으면 마침표도 붙인다.
    """
    if len(item) < max_len - 1:
        return item, False
    chars = [c for c in item if not c.isspace()]
    m = re.search(r"\s*".join(map(re.escape, chars)), context) if chars else None
    if not m:
        return item, True
    stop = stop_at.search(context, m.end())
    end = stop.start() if stop else len(context)
    full = re.sub(r"\s+", " ", context[m.start() : end]).strip()
    if stop and stop.group(0) == "." and full:
        full += "."
    return (full, False) if len(full) <= limit else (item, True)


def _join_split_items(items: list[str], context: str) -> list[str]:
    """AI가 설명서 글을 낱말 중간에서 끊고 다음 항목에 이어 쓴 칸을 다시 붙인다 (끊긴 곳의 띄어쓰기는 원문대로).

    실측(E4B 클래신정, 2026-12-16): ['…스트렙토콕쿠스 피', '오게네스(그룹 A-베타용혈성), …'],
    ['…마크로라이드계 항생물질에 과민반응의', '병력이 있는 환자, …'], ['…복부팽', '감, 구역, …'].
    끊긴 곳만 본다: 앞 항목의 마지막 조각(쉼표 뒤)과 다음 항목의 첫 조각(쉼표 앞)을 이은 글이 설명서에 그대로 있고,
    앞 항목이 쉼표·마침표로 끝나지 않았을 때만 붙인다 ('발진'·'가려움'처럼 원문에서 쉼표로 나뉜 항목은 붙지 않는다).
    """
    if not context:
        return items
    plain_context = _plain(context)
    out: list[str] = []
    for item in items:
        if out and out[-1][-1:] not in ",.;)":
            tail = re.split(r"[,;]", out[-1])[-1].strip()
            head = re.split(r"[,;]", item)[0].strip()
            if tail and head and _plain(tail) + _plain(head) in plain_context:
                chars = [c for c in tail + head if not c.isspace()]
                m = re.search(r"\s*".join(map(re.escape, chars)), context)
                joined = re.sub(r"\s+", " ", context[m.start() : m.end()]) if m else ""
                gap = " " if _boundary_space(joined, tail) else ""
                out[-1] = out[-1].rstrip() + gap + item.lstrip()
                continue
        out.append(item)
    return out


def _boundary_space(joined: str, tail: str) -> bool:
    """원문에서 이은 글(joined)의 tail 끝 바로 뒤가 띄어쓰기인지."""
    n = len(_plain(tail))
    seen = 0
    for i, c in enumerate(joined):
        if not c.isspace():
            seen += 1
            if seen == n:
                return joined[i + 1 : i + 2] == " "
    return False


def _overview_items(fields: dict, key: str, limit: int, context: str = "") -> list[str]:
    value = fields.get(key)
    items = value if isinstance(value, list) else [value] if isinstance(value, str) else []
    raw = [str(item).strip(" ·-*") for item in items]  # 끝 쉼표·마침표는 붙일지 볼 때 쓰고 아래에서 뗀다
    joined = _join_split_items([x for x in raw if x], context)
    out: list[str] = []
    for item in joined:
        item = item.strip(" ,.·-*")
        if item and item not in out:
            out.append(item)
    return out[:limit]


# 증상이 아닌 제목 낱말 ('3. 이상반응')
_NOT_SYMPTOM = {"이상반응", "부작용", "이상사례", "기타"}
# 부작용 칸에 들어온 설명서 구성 말 (실측: 자렐토 '국외 시판후 조사 다음 이상') — 증상이 아니다
# 사람을 가리키는 말도 증상이 아니다 (실측: 렉사프로 흔한 부작용에 '소아')
_LABEL_WORDS = re.compile(
    r"시판\s*후|조사|임상|다음|아래|빈도|환자|보고|평가|결과|대상|투여|이상반응"
    r"|^(?:소아|성인|어린이|고령자|노인|임부|수유부|영아|신생아|청소년)$"
)
# 설명서의 '투여하지 말 것' / '신중히 투여할 것' 부분 (다음 '2. ' 같은 큰 번호 앞까지)
_AVOID_PART = re.compile(r"(?:투여|복용|사용)하지\s*말\s*것(.*?)(?=\n\d{1,2}\.\s|\Z)", re.DOTALL)
_CAUTION_PART = re.compile(r"(?:신중히\s*투여|상의할\s*것)(.*?)(?=\n\d{1,2}\.\s|\Z)", re.DOTALL)
# 사람 칸 다듬기: 괄호 속 영어, '~하고 있으므로,' 같은 앞 이유, 끝의 '환자'
_ENGLISH_PAREN = re.compile(r"\s*\([A-Za-z0-9 ,.-]*\)")
_REASON_HEAD = re.compile(r"^.*?(?:므로|때문에)\s*,?\s*")
_PATIENT_TAIL = re.compile(r"\s*환자(?:에게는|에게|에는|는)?$")


# 꾸밈말 끝 ('있는', '받은', '투여 중인', '관련된', '심한')
_ADNOMINAL_END = re.compile(r"(?:는|은|중인|된|한|던)$")


def _person(item: str) -> str:
    """'이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 환자' → '갈락토오스 불내성이 있는 사람'."""
    item = _REASON_HEAD.sub("", _ENGLISH_PAREN.sub("", item)).strip(" ,.")
    # '출혈 환자(예, 두개내 출혈)'처럼 '환자' 뒤에 괄호가 붙으면 괄호를 떼고 바꾼 뒤 다시 붙인다 (실측: 자렐토)
    tail = re.search(r"\s*\([^()]*\)$", item)
    if tail and _PATIENT_TAIL.search(item[: tail.start()]):
        return _person(item[: tail.start()]) + tail.group(0)
    if _PATIENT_TAIL.search(item):
        item = _PATIENT_TAIL.sub("", item)
        # '과민반응이 있는 환자'처럼 꾸밈말로 끝나면 '사람'만 붙인다 (실측: '과민반응이 있는이 있는 사람')
        if _ADNOMINAL_END.search(item):
            return f"{item} 사람"
        last = item[-1:] if item else ""
        josa = "이" if "가" <= last <= "힣" and _has_batchim(last) else "가"
        item = f"{item}{josa} 있는 사람"
    return item


# 구분 제목이 없는 설명서(e약은요)는 문장으로 가른다: '복용하지 마세요' 문장 / '상의하세요·신중히' 문장
_AVOID_SENTENCE = re.compile(r"(?:복용|투여|사용)하지\s*(?:말|마)")
_CAUTION_SENTENCE = re.compile(r"상의|신중|알리|주의")
# 사람 칸 끝이 이러면 문장이 잘렸거나 사람이 아닌 말 (실측: '…해열진통제를 복용할', '위장출혈을 일으킬 수 있음')
# '…질환, 이러한'처럼 꾸밈말에서 잘린 것('한·된')도 뺀다 (실측)
_NOT_PERSON_END = re.compile(r"(?:할|하는|하고|하여|해서|을|를|에|의|및|또는|음|함|다|요|한|된)$")
# 칸 길이를 다 채워 잘린 칸이 조각 하나뿐이면, 사람을 가리키는 말로 끝날 때만 쓴다 ('…출혈경향이 있는 사람', '고령자', '임부')
_PERSON_WORD_END = re.compile(r"(?:사람|자|부|아|인|여성|남성|어린이)$")
# 사람 칸 최대 글자 수 (services/chat/overview.py의 _OVERVIEW_SCHEMA와 같음)
PERSON_MAX = 40
# 잘린 사람 칸을 원문에서 이어 붙일 때 최대 글자 수 (더 길면 읽기 어려워 이어 붙이지 않는다)
PERSON_LIMIT = 50


def _open_paren_cut(text: str) -> tuple[str, bool]:
    """닫히지 않은 괄호가 있으면 그 앞에서 자른다 ('…출혈경향 환자 (출혈의 위' → '…출혈경향 환자'). (자른 글, 잘랐는지)"""
    i = text.rfind("(")
    if i != -1 and ")" not in text[i:]:
        return text[:i].rstrip(" ,"), True
    return text, False


def _person_pieces(item: str, cut: bool | None = None) -> list[str]:
    """사람 칸 하나를 사람 하나씩으로 나눈다.

    실측: '감정불안, 고령자, …, 위장관궤양 질환, 이러한'처럼 설명서 목록을 한 칸에 넣고 칸 길이에서 잘림.
    칸 길이를 다 채웠으면 마지막 조각은 잘렸다고 보고 뺀다 (닫히지 않은 괄호에서 잘랐으면 그 앞은 온전하다).
    """
    if cut is None:
        cut = len(item) >= PERSON_MAX - 1
    text, paren_cut = _open_paren_cut(item)
    if paren_cut:
        cut = False
    # 괄호 밖 쉼표에서만 나눈다 ('출혈 환자(예, 두개내 출혈, 위장관 출혈)'는 한 사람)
    pieces = [p.strip(" ,.") for p in re.split(r",(?![^()]*\))", text)]
    pieces = [p for p in pieces if p]
    if cut and len(pieces) > 1:
        pieces = pieces[:-1]
    elif cut and pieces and not _PERSON_WORD_END.search(_person(pieces[0])):
        pieces = []
    return pieces


def _part(pattern: re.Pattern[str], context: str, key: str) -> str:
    """설명서의 해당 부분. 구분 제목이 없으면 해당하는 문장들, 그것도 없으면 빈 글 (아무 문장으로나 확인하지 않도록)."""
    parts = [m.group(1) for m in pattern.finditer(context)]
    if parts:
        return " ".join(parts)
    sentence_pattern = _AVOID_SENTENCE if key == "avoid" else _CAUTION_SENTENCE
    sentences = [x for x in _SENTENCE_GAP.split(context)[::2] if sentence_pattern.search(x)]
    if key == "caution":
        # '복용하지 마세요' 문장은 조심할 사람이 아니라 먹으면 안 되는 사람
        sentences = [x for x in sentences if not _AVOID_SENTENCE.search(x)]
    return " ".join(sentences)


def _ungrounded_amounts(text: str, context: str) -> list[str]:
    """'2정', '3회'처럼 숫자+단위가 근거에 같은 단위로 없는 것. 숫자만 따로 보면 다른 곳의 숫자('2)', 'CYP3A4')로 통과된다."""
    plain = re.sub(r"\s+", "", context)
    return [m.group(0) for m in _DOSE_AMOUNT.finditer(text) if re.sub(r"\s+", "", m.group(0)) not in plain]


# 용법 칸 최대 글자 수 (services/chat/overview.py의 _OVERVIEW_SCHEMA와 같음)
USAGE_MAX = 70
# 잘린 용법을 원문에서 이어 붙일 때 최대 글자 수
USAGE_LIMIT = 120
# 끝맺지 못한 괄호 덧말 ('(개인별로 차이가 있으나)')
_DANGLING_PAREN = re.compile(r"\s*\([^()]*(?:나|고|며|서|면|지만|는데)\)\s*$")


def _trim_cut_usage(text: str) -> str:
    """칸 길이에서 잘린 용법은 마지막 복용량(과 바로 뒤 닫힌 괄호)까지만 남긴다.

    실측: '…1일 3~4회(4-6시간 마다) 필요 시 물 없이 혀 위에 놓고 직접'. 복용량이 없으면 빈 글 (줄을 뺀다).
    """
    text, _ = _open_paren_cut(text)
    last = None
    for last in _DOSE_AMOUNT.finditer(text):
        pass
    if last is None:
        return ""
    end = last.end()
    paren = re.match(r"\s*\([^()]*\)", text[end:])
    if paren:
        end += paren.end()
    return text[:end]


def _usage(text: str, cut: bool | None = None) -> str:
    """용법은 첫 문장에서 의사용 말을 뺀 앞부분만 ('성인 : …로서 1회 112.5 mg을 1일 2회 … 경구투여한다. 증상에 따라 …')."""
    first, *rest = re.split(r"\.(?!\d)\s*", text, maxsplit=1)
    # 첫 문장이 끝나지 않은 채 칸 길이를 다 채웠을 때만 잘렸다고 본다 (첫 문장이 끝났으면 뒤쪽이 잘려도 상관없다)
    if cut is None:
        cut = len(text) >= USAGE_MAX - 1
    text = _trim_cut_usage(first) if not rest and cut else first
    text = _DANGLING_PAREN.sub("", text)
    text = re.sub(r"\S+로서\s*", "", text)
    text = re.sub(r"\s*:\s*", " ", text)
    verb = re.search(r"\s*(?:경구)?(?:투여|복용)(?:한다|합니다|해요|하세요|하십시오)?$", text)
    if verb:
        text = text[: verb.start()]
        # '식후 경구투여한다' → '식후'는 되지만, '혀 위에 놓고 직접 복용'에서 '복용'을 빼면 '…직접'으로 끝나 잘린 것처럼 보인다 (실측)
        # '식사와 함께 투여한다' → '…함께'로 끝나도 마찬가지 (실측: 자렐토)
        if re.search(r"(?:고|서|어|여|접|로|게|이|께|히)$", text.rstrip(" ,(")):
            text = text.rstrip(" ,(") + " 복용"
    return text.strip(" ,(")


# 상호작용을 AI가 문장으로 쓰지 못하면 설명서 괄호 속 약 이름으로 만든다 ('저해하는 약물(이트라코나졸, 에리트로마이신 등)')
_DRUG_LIST = re.compile(r"\(([가-힣A-Za-z]+(?:,\s*[가-힣A-Za-z]+)+)(?:\s*등)?\)")
_INTERACTION_PART = re.compile(r"상호작용:?(.*?)(?=\n- |\Z)", re.DOTALL)


def _interaction_fallback(context: str) -> str | None:
    m = _INTERACTION_PART.search(context)
    names = _DRUG_LIST.findall(m.group(1)) if m else []
    if not names:
        return None
    # '(예, 케토코나졸, …)'의 '예'는 약 이름이 아니다 (실측: '설명서에 예, 케토코나졸 …')
    names = [n.strip() for n in names[0].split(",") if n.strip() not in ("예", "등")]
    if len(names) < 2:
        return None
    drugs = ", ".join(names[:4])
    return f"설명서에 {drugs} 등과 함께 쓸 때 주의하라고 적혀 있어요. 다른 약을 먹고 있다면 의사나 약사에게 알리세요."


# 낱말 칸의 최대 글자 수 (services/chat/overview.py의 _OVERVIEW_SCHEMA와 같음). 이 길이를 채운 칸은 잘렸을 수 있다
TERM_MAX = {"efficacy": 30, "common_side_effects": 15, "serious_side_effects": 20}
# 설명서의 분류 제목 ('혈액계 : ', '간장 : ')
_CATEGORY_HEAD = re.compile(r"^[가-힣A-Za-z]+\s*:\s*")
# 조사로 끝난 조각 ('온몸이') — 낱말이 아니라 문장이 잘린 것
# 이어지는 말로 끝난 조각도 문장이 잘린 것 (실측: '조직 또는 기관으로부터의 치명적이거나')
_PIECE_PARTICLE = re.compile(r"(?:이|가|을|를|의|에|은|는|과|와|및|또는|거나|이나|으로|부터|에서|하고|하며|하여|되어|되고|이며)$")
# 심한 부작용으로만 보여 줄 말 (흔한 부작용에 넣지 않는다)
# (실측: 타이레놀 흔한 부작용에 '천식발작'이 나옴)
_SERIOUS_WORDS = re.compile(
    r"쇼크|쇽|아나필락시스|혈소판|과립구|백혈구|폐렴|황달|간기능|간장애|간\s*손상|횡문근|스티븐스|독성표피"
    r"|천식|호흡곤란|혈관부기|혈관부종|청색증|용혈|천공|위장출혈|저혈압|의식|경련|실신"
)
# 쇼크·과민 반응 뒤 괄호 속 증상 ('쇽 증상(호흡곤란, 온몸이 붉어짐, 혈관부기, 두드러기 등)')은 그 반응의 증상이지 흔한 부작용이 아니다
# (실측: AI가 '붉어짐', '혈관부기'를 따로 떼어 흔한 부작용에 넣음). 띄어쓰기를 지운 근거에서 찾는다
_SERIOUS_PAREN = re.compile(r"(?:쇼크|쇽|아나필락시스|과민증상|과민반응)[가-힣]{0,4}\(([^()]*)\)")


# 낱말 칸을 이어 붙일 때 최대 글자 수 (효능은 '…수술을 받은 성인 환자의 정맥혈전색전증 예방'처럼 길 수 있다)
TERM_LIMIT = {"efficacy": 60, "common_side_effects": 25, "serious_side_effects": 25}


def cell_limits(key: str, max_len: int, limit: int, limits: dict[str, int] | None) -> tuple[int, int]:
    """칸 글자 수 제한(max_len)과 원문에서 이어 붙일 때의 최대 길이(limit).

    limits를 주면(항목별 정리가 실제로 건 제한, 2026-12-16부터 넉넉함) 그 값을 쓰고, 이어 붙일 길이도 그만큼 넉넉하게 본다.
    """
    if not limits or key not in limits:
        return max_len, limit
    new_max = limits[key]
    return new_max, max(limit, new_max + 40)


def _terms(fields: dict, key: str, plain_context: str, context: str = "", limits: dict[str, int] | None = None) -> list[str]:
    """낱말 칸을 낱말 하나씩으로 다듬는다.

    실측: '쇽 증상(호흡곤란, 온몸이', '혈액계 : 백혈구감소', 'ALT의 상'처럼 설명서 글을 칸 길이까지 잘라 넣음.
    """
    out: list[str] = []
    # 괄호 덧말을 뺀 조각('…수술을 받은 성인 환자의 … 예방')은 원문에서 괄호를 빼야 이어진다
    unparen_context = re.sub(r"\([^()]*\)", "", plain_context)
    for item in _overview_items(fields, key, 6, context):
        # 칸 길이를 다 채웠으면 끝이 잘렸다고 본다 (원문에서 이어 붙였으면 온전하다).
        max_len, limit = cell_limits(key, TERM_MAX[key], TERM_LIMIT[key], limits)
        item, cut = _complete_cut(item, context, max_len, limit)
        # 괄호 덧말을 먼저 뺀다: '쇽 증상(호흡곤란, 온몸이 붉어짐, 혈관부기)'의 괄호 속은 쇽의 증상이지 따로 된 부작용이 아니다
        # (실측: 쉼표로 먼저 나눠 '붉어짐, 혈관부기'·'느린 맥, 식은땀'이 흔한 부작용으로 나옴). 닫히지 않은 괄호는 그 앞에서 자른다
        text = re.sub(r"\([^()]*\)", "", item)
        if "(" in text:
            text, cut = text[: text.index("(")], False
        pieces = [p.strip() for p in re.split(r"[,ㆍ·]", text)]
        if cut and len(pieces) > 1:
            pieces = pieces[:-1]
        for piece in pieces:
            piece = re.sub(r"\s*등$", "", _CATEGORY_HEAD.sub("", piece).replace(")", "")).strip()
            if (
                2 <= len(piece) <= TERM_LIMIT[key]
                # 'AST'·'ALT' 같은 검사 이름만 있는 조각은 증상이 아니다
                and not re.fullmatch(r"[A-Za-z0-9 ]+", piece)
                and not (key != "efficacy" and _LABEL_WORDS.search(piece))
                and piece not in out
                and piece not in _NOT_SYMPTOM
                and not _PIECE_PARTICLE.search(piece)
                and (_grounded_term(piece, plain_context) or _grounded_term(piece, unparen_context))
            ):
                out.append(piece)
    return out
