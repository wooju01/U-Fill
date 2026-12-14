"""여러 규칙이 같이 쓰는 글자 도구: 받침 확인, 답에 약 이름이 나왔는지."""

import re
from difflib import SequenceMatcher


def _has_batchim(char: str) -> bool:
    return (ord(char) - 0xAC00) % 28 != 0


# 여러 약 질문: 약마다 문단을 나누고, 자료를 못 찾은 약은 AI에게 묻지 않고 안내만 한다
# (실측: 한 번에 답하게 하면 자료가 없는 약을 "염증과 통증을 덜어주는 약"처럼 지어냄 — 숫자가 없어 숫자 검사로 못 막음)
_NAME_WORD = re.compile(r"[가-힣A-Za-z0-9]+")
_NAME_SIMILAR = 0.7


def _plain_name(name: str) -> str:
    return re.sub(r"\s+", "", name)


def mentions_name(sentence: str, name: str) -> bool:
    """문장이 그 약을 말하는지. AI가 오타를 고쳐 적은 이름('소염진퉁정' → '소염진통정')도 같은 약으로 본다."""
    target = _plain_name(name)
    if not target:
        return False
    if target in _plain_name(sentence):
        return True
    for word in _NAME_WORD.findall(sentence):
        head = word[: len(target)]  # 뒤에 붙은 조사는 뗀다
        if len(head) >= 3 and head[0] == target[0] and SequenceMatcher(None, head, target).ratio() >= _NAME_SIMILAR:
            return True
    return False


# 코드가 만든 목록의 약 이름 링크 '[타론캡슐](drug:12)' — 화면이 누르면 약 상세 창을 띄운다 (사람 약 번호만).
# AI 글에는 쓰지 않고, AI에게 넘기는 대화 기록에서는 지운다 (번호를 숫자로 옮겨 적으면 숫자 검사에 걸림)
_DRUG_LINK = re.compile(r"\[([^\[\]\n]+)\]\(drug:\d+\)")


def drug_link(name: str, drug_id: int | None) -> str:
    """약 번호를 알면 링크로, 모르면 이름 그대로."""
    return f"[{name}](drug:{drug_id})" if drug_id is not None else name


def strip_drug_links(text: str) -> str:
    return _DRUG_LINK.sub(r"\1", text)
