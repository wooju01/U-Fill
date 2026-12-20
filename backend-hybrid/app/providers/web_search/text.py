"""백과사전 검색(위키백과·네이버)이 같이 쓰는 글자 처리: 질문에서 약 이름 후보 뽑기, 약 관련 문서 판단, HTML 태그 지우기."""

import html
import re
from difflib import SequenceMatcher

# 단어 끝에 붙는 조사 (한 번만 뗀다)
PARTICLE = re.compile(r"(이랑|랑|하고|이나|이는|이가|이야|이에요|예요|은요|는요|에서|은|는|을|를|과|와|의|도|에|가|이|야)$")

# 붙여 쓴 질문 끝의 흔한 말. 여러 번 뗀다
# ("타이레놀같이먹어도돼" → "타이레놀같이먹어도" → "타이레놀같이" → "타이레놀", "타이레놀은뭐야" → "타이레놀은" → "타이레놀",
#  "소염진통제효과좀" → "소염진통제효과" → "소염진통제")
QUESTION_ENDING = re.compile(
    r"(뭐야|뭐예요|뭔가요|뭐임|알려줘|알려주세요|괜찮아|괜찮나요|어때요|어때|되나요|돼요|돼|"
    r"먹어도|먹으면|먹고|먹어야해|먹어야돼|먹어야|먹나요|먹어요|마셔도|마시면|같이|함께|있어요|있어|있나요|있니|씩|좀|효과|효능|부작용|주의사항)$"
)

# 약 이름이 아닌 흔한 말
STOPWORDS = {
    "먹어도", "먹으면", "먹을", "먹고", "같이", "함께", "부작용", "효능", "주의", "주의사항", "복용", "복용법",
    "하루", "얼마나", "어떻게", "언제", "뭐야", "뭐예요", "무엇", "알려줘", "알려", "주세요", "괜찮아",
    "되나요", "돼요", "있어", "있나요", "없어", "그럼", "그리고", "오늘", "내가", "사용법", "정보", "약은",
    "먹어", "먹는", "먹은", "마셔", "마셔도", "마시면", "마실", "드셔도", "드시면", "얼마", "몇", "알약", "조심", "조심할", "주의할", "피해야", "있을까", "궁금해",
    "몇개", "몇알", "몇번", "몇", "효과", "효과좀", "좀",
    "상호작용", "상호", "작용", "병용", "병용금기", "금기", "주의점", "약물", "확인", "여부",
    "음식", "먹을때", "먹을", "때", "주의해야할", "주의해야", "안되는", "안", "되는", "음료", "같이먹으면",
    "관하여", "관해서", "대하여", "대해서",
}

# 약 관련 문서인지 판단하는 단어 (하나라도 있어야 근거로 쓴다)
DRUG_WORDS = re.compile(
    r"의약품|약물|성분|치료제|진통|해열|소염|항염|항생|제제|처방|효능|복용|영양제|비타민|건강기능식품|지방산|보충제|백신|호르몬"
)

WORD = re.compile(r"[가-힣A-Za-z][가-힣A-Za-z0-9\-]+")

# 붙여 쓴 말 가운데서 약 이름을 나누는 연결어 ("이부프로펜이랑타이레놀" → 이부프로펜 / 타이레놀)
JOINER = re.compile(r"이랑|랑|하고|및")

_TAG = re.compile(r"<[^>]+>")


def split_words(text: str) -> list[str]:
    """띄어쓰기·연결어로 나눈 단어 목록 (원래 순서)."""
    return [part for w in WORD.findall(text) for part in JOINER.split(w) if part]


def clean_word(word: str) -> str:
    """질문 끝말과 조사를 뗀다 ("타이레놀은뭐야" → "타이레놀"). 끝말은 여러 개 붙어 있을 수 있어 반복해서 뗀다."""
    for _ in range(4):
        stripped = QUESTION_ENDING.sub("", word)
        if stripped == word or len(stripped) < 2:
            break
        word = stripped
    return PARTICLE.sub("", word)


def keywords(text: str, limit: int = 3) -> list[str]:
    """검색어로 쓸 약 이름 후보. 최근 말(뒤쪽)부터, 흔한 말은 뺀다."""
    seen: dict[str, None] = {}
    for word in reversed(split_words(text)):
        w = clean_word(word)
        if len(w) >= 2 and w not in STOPWORDS:
            seen.setdefault(w, None)
    return list(seen)[:limit]


def clean_query(text: str) -> str:
    """AI가 적은 검색어에서 흔한 말을 빼고 약 이름만 남긴다 ('콜라 타이레놀 상호작용' → '콜라 타이레놀').

    AI는 약 이름을 조사 없이 적으므로 조사는 떼지 않는다 ('판콜에이'가 '판콜에'로 보이지 않도록). 원래 순서를 지킨다.
    """
    words = [w for w in WORD.findall(text) if w not in STOPWORDS and clean_word(w) not in STOPWORDS and len(w) >= 2]
    return " ".join(dict.fromkeys(words))


# 이름 제안 기준: 질문한 이름과 글자가 이만큼 겹쳐야 '혹시 이 약?'으로 보여 준다 (판콜애이 ↔ 판콜에이 0.75)
SIMILAR_RATIO = 0.7


def _prefix_ratio(word: str, name: str) -> float:
    """name의 앞부분(길이 ±1)과 word가 얼마나 비슷한지 (판콜애이 ↔ 판콜에이내복액의 '판콜에이')."""
    return max(
        SequenceMatcher(None, word, name[:n]).ratio() for n in range(max(1, len(word) - 1), len(word) + 2)
    )


def raw_word(text: str, word: str) -> str:
    """keywords()가 뽑은 word의 원래 모습 (조사·끝말을 떼기 전, '판콜애' → '판콜애이'). 못 찾으면 word."""
    return next((w for w in split_words(text) if clean_word(w) == word), word)


def similar_names(word: str, names: list[str], limit: int = 3) -> list[str]:
    """오타로 보이는 word와 비슷한 이름들 (비슷한 순). word가 그대로 들어간 이름은 오타가 아니므로 뺀다."""
    if len(word) < 3:
        return []
    scored = {}
    for name in names:
        # 오타는 보통 첫 글자는 맞게 친다 (프리네어캡슐 → 올프리캡슐처럼 가운데 글자만 겹치는 다른 약을 막는다)
        if len(name) < 2 or word in name or name[0] != word[0]:
            continue
        ratio = _prefix_ratio(word, name)
        if ratio >= SIMILAR_RATIO:
            scored[name] = max(ratio, scored.get(name, 0))
    return sorted(scored, key=lambda n: -scored[n])[:limit]


def strip_html(text: str) -> str:
    """검색 결과의 <b> 같은 태그와 &amp; 같은 기호를 지운다."""
    return html.unescape(_TAG.sub("", text or "")).strip()
