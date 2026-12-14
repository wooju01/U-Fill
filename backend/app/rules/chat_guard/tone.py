"""말투: 목록·굵은 글씨 풀기, 해요체 바꾸기, 문단 나누기."""

import re

from app.rules.chat_guard.text import _has_batchim, mentions_name
from app.rules.chat_guard.safety import _SENTENCE_GAP


# 줄 앞의 목록 기호 (*, -, •, 1.) 와 굵은 글씨 표시
_LIST_MARK = re.compile(r"^\s*(?:[*\-•]|\d+[.)])\s+")
_BOLD = re.compile(r"\*\*(.+?)\*\*")
# 굵은 글씨·목록을 정리하고도 남은 별표 (기울임 '*…*', 문장으로 나뉘어 짝을 잃은 별표).
# 실측: LFM3가 '*설명서에는 … 적혀 있어요.*'처럼 기울임을 써서 별표가 그대로 보임
_STRAY_STAR = re.compile(r"\*+")
# 문장이 이미 끝났는지 (마침표·물음표·느낌표, 닫는 괄호·따옴표 뒤도)
_SENTENCE_END = re.compile(r"[.!?。][)\]\"'”’]*$")


def flatten_markdown(reply: str) -> str:
    """목록·굵은 글씨로 된 답변을 이어진 문장으로 바꾼다. 목록이 없으면 그대로 돌려준다."""
    text = _BOLD.sub(r"\1", reply)
    lines = [line.strip() for line in text.splitlines()]
    if not any(_LIST_MARK.match(line) for line in lines):
        return _STRAY_STAR.sub("", text)
    lines = [line for line in lines if line]
    parts = []
    for i, line in enumerate(lines):
        is_item = bool(_LIST_MARK.match(line))
        line = _LIST_MARK.sub("", line).strip()
        # '다음과 같습니다:'처럼 목록을 여는 문장의 콜론은 마침표로
        if line.endswith(":"):
            line = line[:-1] + "."
        elif is_item and not _SENTENCE_END.search(line):
            # 끝맺지 않은 목록 항목: 다음 줄도 항목이면 쉼표, 아니면 마침표로 닫는다.
            # 그냥 이어 붙이면 항목들과 다음 문장이 한 문장이 되어 나열 검사가 문장째 뺀다
            # (실측 LFM3: '- 타론캡슐(…)' 줄들 뒤의 '추가 정보가…'까지 한 문장 → 약 목록이 통째로 빠짐)
            following = lines[i + 1] if i + 1 < len(lines) else ""
            line += "," if _LIST_MARK.match(following) else "."
        parts.append(line)
    return _STRAY_STAR.sub("", " ".join(parts))


# '~습니다'체 → '~요'체. 흔하고 바꿔도 뜻이 같은 어미만 바꾼다 (다릅니다·높습니다처럼 불규칙한 것은 그대로)
_ENDINGS: tuple[tuple[str, str], ...] = (
    ("하시기 바랍니다", "하세요"),
    ("시기 바랍니다", "세요"),
    ("십시오", "세요"),
    ("있습니다", "있어요"),
    ("없습니다", "없어요"),
    ("않습니다", "않아요"),
    ("좋습니다", "좋아요"),
    # 실측: '술을 마시고 머리가 아플 때 먹는 약은 다음과 같습니다.'
    ("같습니다", "같아요"),
    ("겠습니다", "겠어요"),
    ("했습니다", "했어요"),
    ("였습니다", "였어요"),
    ("었습니다", "었어요"),
    ("았습니다", "았어요"),
    ("받습니다", "받아요"),
    ("드립니다", "드려요"),
    ("됩니다", "돼요"),
    ("합니다", "해요"),
    ("줍니다", "줘요"),
    ("납니다", "나요"),
)
_END = r"(?=[\s.,!?)]|$)"
_IPNIDA = re.compile(r"([가-힣])입니다" + _END)


# 반말로 끝난 문장 ('~약이야.', '~있어.') — 반말로 물으면 4B가 따라서 반말로 답한다 (실측: '나프록센 성분의 약이야.')
# 물음표로 끝난 말은 되묻는 말이라 그대로 둔다 ('마셔도 돼?'를 '마셔도 돼요?'로 바꾸면 단정 문장처럼 보인다)
_SENT_END = r"(?=[.!]|\s*$)"
_BANMAL_IYA = re.compile(r"([가-힣])이야" + _SENT_END, re.MULTILINE)
_BANMAL_YA = re.compile(r"([가-힣])야" + _SENT_END, re.MULTILINE)
_BANMAL_EO = re.compile(r"(있어|없어|돼|해|좋아|않아|같아|봐|줘)" + _SENT_END, re.MULTILINE)
# '~다'로 끝난 평서문 (실측: 프롬프트의 '확인된 경고가 없다'를 그대로 베껴 '확인된 경고가 없다.'로 답함)
_PLAIN_DA = re.compile(r"(없|있|된|않|좋|한)다" + _SENT_END, re.MULTILINE)
_PLAIN_DA_TO = {"없": "없어요", "있": "있어요", "된": "돼요", "않": "않아요", "좋": "좋아요", "한": "해요"}
# 설명서 말투 '~었다·~는다' (실측: AI가 허가정보를 그대로 옮겨 '…입증되었다.', '…병용하지 않는다.', '…영향을 미친다.')
_PLAIN_MORE: tuple[tuple[re.Pattern[str], str], ...] = tuple(
    (re.compile(old + _SENT_END, re.MULTILINE), new)
    for old, new in (
        # ㅆ 받침 + 다 ('되었다·했다·갔다·그랬다') → '~어요'
        (r"([가-힣])다", lambda m: m.group(1) + "어요" if (ord(m.group(1)) - 0xAC00) % 28 == 20 else m.group(0)),
        (r"하다", "해요"),
        (r"않는다", "않아요"),
        (r"없는다", "없어요"),
        (r"미친다", "미쳐요"),
        (r"나타난다", "나타나요"),
        (r"생긴다", "생겨요"),
        (r"([높늘줄])인다", lambda m: m.group(1) + "여요"),
        (r"([시걸])킨다", r"\1켜요"),
        (r"걸린다", "걸려요"),
        (r"준다", "줘요"),
        (r"것이다", "거예요"),
        (r"([가-힣])이다", lambda m: m.group(1) + ("이에요" if _has_batchim(m.group(1)) else "예요")),
    )
)
# '해야.', '먹어야.'처럼 '야'가 '~해야'의 끝인 말은 바꾸지 않는다
_NOT_YA = set("해어아워와려")


def _soften_banmal(reply: str) -> str:
    reply = _BANMAL_IYA.sub(lambda m: m.group(1) + "이에요", reply)
    reply = _BANMAL_YA.sub(
        lambda m: m.group(0) if m.group(1) in _NOT_YA or _has_batchim(m.group(1)) else m.group(1) + "예요", reply
    )
    for pattern, new in _PLAIN_MORE:
        reply = pattern.sub(new, reply)
    reply = _PLAIN_DA.sub(lambda m: _PLAIN_DA_TO[m.group(1)], reply)
    return _BANMAL_EO.sub(lambda m: m.group(1) + "요", reply)


def soften_endings(reply: str) -> str:
    """'~습니다', '~십시오'·반말로 끝난 말을 친근한 '~요'로 바꾼다 (MedGemma가 해요체 지시를 자주 어김)."""
    for old, new in _ENDINGS:
        reply = re.sub(old + _END, new, reply)
    # '입니다'는 앞 글자 받침에 따라 '이에요'/'예요' ('약입니다' → '약이에요', '해열제입니다' → '해열제예요')
    reply = _IPNIDA.sub(lambda m: m.group(1) + ("이에요" if _has_batchim(m.group(1)) else "예요"), reply)
    return _soften_banmal(reply)


# 문단 나누기: 4B가 답을 한 덩어리로 붙여 써서 읽기 힘들다. 문장의 주제가 바뀌거나 한 문단이 길어지면 줄을 띄운다.
# 앞에서부터 처음 맞는 주제를 쓴다 (상담 안내가 가장 먼저 — '부작용이 나타나면 의사와 상의하세요'는 상담 문단)
_TOPICS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("상담", re.compile(r"의사|약사|상담|상의")),
    ("상호작용", re.compile(r"함께|같이|병용|상호작용")),
    ("부작용", re.compile(r"부작용|이상반응|나타날\s*수")),
    ("주의", re.compile(r"(?:투여|복용|사용|드시|먹으)(?:하)?(?:면|해서는)\s*안|금기|신중|주의|피하")),
    ("효능", re.compile(r"효능|효과|치료|완화|사용(?:돼|되|해|합)")),
)
PARAGRAPH_MAX_SENTENCES = 3
PARAGRAPH_GAP = "\n\n"


def sentence_topic(sentence: str) -> str | None:
    return next((name for name, pattern in _TOPICS if pattern.search(sentence)), None)


class ParagraphBreaker:
    """문장을 하나씩 받아 그 문장 앞에 넣을 사이 글자('', ' ', 줄 띄움)를 정한다. 스트리밍과 최종 답변이 같이 쓴다.

    names를 주면(여러 약 질문) 주제 대신 약 이름이 바뀔 때 문단을 나눈다 (약마다 한 문단).
    """

    def __init__(self, names: tuple[str, ...] | list[str] = ()) -> None:
        self.names = tuple(names)
        self.topic: str | None = None
        self.count = 0

    def gap_before(self, sentence: str) -> str:
        if self.names:
            topic = next((n for n in self.names if mentions_name(sentence, n)), None)
        else:
            topic = sentence_topic(sentence)
        if self.count == 0:
            gap = ""
        elif self.count >= PARAGRAPH_MAX_SENTENCES or (topic and self.topic and topic != self.topic):
            gap = PARAGRAPH_GAP
        else:
            gap = " "
        if gap == PARAGRAPH_GAP:
            self.topic, self.count = None, 0
        self.topic = self.topic or topic
        self.count += 1
        return gap


def paragraphize(reply: str, names: tuple[str, ...] | list[str] = ()) -> str:
    """답변을 주제별(여러 약이면 약별) 짧은 문단(최대 3문장)으로 나눈다."""
    breaker = ParagraphBreaker(names)
    sentences = [s.strip() for s in _SENTENCE_GAP.split(reply)[::2] if s.strip()]
    return "".join(breaker.gap_before(s) + s for s in sentences)
