"""백과사전 검색(위키백과·네이버)이 같이 쓰는 글자 처리: 질문에서 약 이름 후보 뽑기, 약 관련 문서 판단, HTML 태그 지우기."""

import html
import re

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


def strip_html(text: str) -> str:
    """검색 결과의 <b> 같은 태그와 &amp; 같은 기호를 지운다."""
    return html.unescape(_TAG.sub("", text or "")).strip()
