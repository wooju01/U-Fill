"""누구에게 하는 말인지: 동물이면 수의사, 전문의약품은 임의로 끊지 않기, 답에 나온 약 이름 확인."""

import re

from app.rules.chat_guard.text import _has_batchim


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
