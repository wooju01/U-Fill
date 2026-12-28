"""누구에게 하는 말인지: 동물이면 수의사, 전문의약품은 임의로 끊지 않기, 답에 나온 약 이름 확인."""

import re

from app.rules.chat_guard.text import _has_batchim
from app.rules.chat_guard.safety import _SENTENCE_GAP


# 동물용 약 답변: 상담 대상은 의사·약사가 아니라 수의사다 (사용자 요청)
_VET_PAIRS = re.compile(r"의사\s*(?:나|또는|와|·|,)\s*약사")
_VET_SINGLE = re.compile(r"(?<!수)의사(?!용|결정|소통|표현)")
ANIMAL_WORDS = re.compile(r"강아지|고양이|반려|동물|애완|가축|수의사|댕댕이|멍멍이|냥이")


def plain_shock(text: str) -> str:
    """설명서 표기 '쇽'을 '쇼크'로 (사용자 지적: '쇽'은 쇼크인지 속쓰림인지 헷갈린다). 답에 마지막으로 한 번 적용한다."""
    return text.replace("쇽", "쇼크")


def to_vet_voice(text: str) -> str:
    """'의사나 약사와 상담하세요' → '수의사와 상담하세요', '처방한 의사' → '처방한 수의사'."""
    return _VET_SINGLE.sub("수의사", _VET_PAIRS.sub("의사", text))


# 전문의약품: '복용을 중단하세요'를 처방 의사에게 연락하라는 말로 바꾼다.
# 와파린·혈압약·항경련제처럼 스스로 끊으면 더 위험한 약이 있다 (일반의약품 설명서의 '복용을 중지하고 상의'는 그대로 둔다)
RX_STOP = "약을 임의로 끊지 말고 처방한 의사에게 바로 연락하세요."
# '복용을 중단하세요', '와파린을 끊으세요', '그만 드세요' (RX_STOP의 '끊지 말고'는 걸리지 않는다)
_SELF_STOP = re.compile(r"(중단|중지)\s*(하|해)|끊(으세요|어야|고|으시|는\s*것|어요)|그만\s*(드세요|드시|복용|먹)")
# 앞의 조건 부분 ('두드러기가 나타났다면 ', '속쓰림이 심해지면 ')
_CONDITION = re.compile(r"^(.*?(?:면|경우에는|경우|때는|때))[\s,]")


def no_self_stop(sentence: str) -> str:
    """전문의약품 답변의 '복용을 중단하세요' 문장을 '임의로 끊지 말고 처방한 의사에게 연락하세요'로 바꾼다."""
    if not _SELF_STOP.search(sentence):
        return sentence
    m = _CONDITION.match(sentence)
    if m and not _SELF_STOP.search(m.group(1)):
        return f"{m.group(1)} {RX_STOP}"
    return RX_STOP


def no_self_stop_all(reply: str) -> str:
    parts = _SENTENCE_GAP.split(reply)
    return "".join(no_self_stop(p) if i % 2 == 0 else p for i, p in enumerate(parts))


def _topic_particle(name: str) -> str:
    last = name.rstrip()[-1]
    return "은" if "가" <= last <= "힣" and _has_batchim(last) else "는"


# 식약처가 제때 답하지 않아 공식 설명서·허가 상태를 보지 못했을 때
LOOKUP_FAILED_NOTE = "식약처에서 약 정보를 확인하지 못했어요. 잠시 뒤 다시 물어봐 주세요."
_PERMIT_ENDED = {"취하": "허가가 취하된", "취소": "허가가 취소된", "유효기간만료": "허가 유효기간이 끝난"}


def cancelled_note(name: str, state: str, date: str | None) -> str:
    """허가가 끝난 약이라는 안내 (약 봉투 화면 DrugName.jsx와 같은 문구). 사실이라 AI가 아니라 규칙이 답 맨 앞에 붙인다."""
    name = re.sub(r"\(.*?\)", "", name).strip() or name
    what = _PERMIT_ENDED.get(state, f"허가 상태가 '{state}'인")
    day = f" ({date[:4]}년 {int(date[4:6])}월 {int(date[6:])}일)" if date else ""
    return f"{name}{_topic_particle(name)} 식약처 {what} 약이에요{day}. 지금 드시고 있다면 약사에게 확인해 주세요."


def missing_drug_note(name: str) -> str:
    return f"{name}{_topic_particle(name)} 찾은 자료가 없어요. 약 이름이 맞는지 확인해 주세요."
