"""채팅 안전 규칙 (F07).

응급으로 보이는 표현이 있으면 AI에게 넘기지 않고 고정 안내 문구를 돌려준다.
판정은 이 규칙이 하고, AI는 판정하지 않는다. 아래 표현 목록은 예시이며 계속 보완한다.
FastAPI·DB에 의존하지 않는 순수 함수만 둔다.
"""

import re
from dataclasses import dataclass

EMERGENCY_PATTERNS: tuple[str, ...] = (
    r"숨\s*(이|을)?\s*(안|못)\s*쉬",
    r"의식\s*(이|을)?\s*(없|잃)",
    r"과다\s*복용",
    r"(한꺼번에|한\s*번에|많이|통째로)\s*(다\s*)?(먹었|삼켰)",
    r"경련",
    r"자살|죽고\s*싶",
)

EMERGENCY_REPLY = (
    "응급 상황일 수 있습니다. 지금 바로 119에 연락하거나 가까운 응급실을 방문하세요. "
    "마음이 힘드시다면 자살예방상담전화 109에서 24시간 상담받을 수 있습니다."
)

NO_SOURCE_REPLY = (
    "질문과 관련된 약 정보를 찾지 못했습니다. 약 이름이나 성분 이름을 넣어 다시 질문해 주세요. "
    "정확한 내용은 의사 또는 약사와 상담하세요."
)


WEB_NUMBER_REPLY = (
    "웹 검색 결과로 만든 답변에 숫자(용량·횟수·나이 등)가 들어 있어 보여 드리지 않습니다. "
    "웹 정보의 숫자는 확인되지 않았으니, 아래 링크를 직접 확인하고 복용량은 의사 또는 약사와 상담하세요."
)

UNGROUNDED_REPLY = (
    "AI 답변에 약 정보에 없는 숫자(용량·횟수·나이 등)가 들어 있어 보여 드리지 않습니다. "
    "아래 근거 약 정보를 직접 확인하고, 복용량은 의사 또는 약사와 상담하세요."
)

# 숫자 하나 (1, 500, 0.5, 1,000)
_NUMBER = re.compile(r"\d+(?:[.,]\d+)*")


@dataclass(frozen=True)
class GuardResult:
    emergency: bool
    matched: tuple[str, ...] = ()


def check_message(text: str, patterns: tuple[str, ...] = EMERGENCY_PATTERNS) -> GuardResult:
    """사용자 메시지에서 응급 표현을 찾는다."""
    matched = tuple(m.group(0) for p in patterns if (m := re.search(p, text)))
    return GuardResult(emergency=bool(matched), matched=matched)


def ungrounded_numbers(reply: str, context: str) -> tuple[str, ...]:
    """AI 답변의 숫자 중 근거(context)에 없는 것을 돌려준다.

    소형 모델은 근거에 없는 용량·횟수·나이를 지어내므로, 숫자는 근거에 있는 것만 허용한다.
    """
    allowed = {n.replace(",", "") for n in _NUMBER.findall(context)}
    return tuple(n for n in _NUMBER.findall(reply) if n.replace(",", "") not in allowed)
