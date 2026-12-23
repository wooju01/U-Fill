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


# 코드가 답 아래에 붙인 목록 — 증상 근거('**근거** … - **약** — 효능 원문: …', 고른 기준, 상담 안내)와
# 내 기록('**2026년 12월 11일에 받은 약**' + '- **약** · 마약류(…) — 효능')
_EVIDENCE_HEAD = re.compile(r"^\*\*근거\*\*", re.M)
_EVIDENCE_ITEM = re.compile(r"^- \*\*(.+?)\*\* — ", re.M)
_EVIDENCE_LINE = re.compile(r"^\*\*근거\*\*[^\n]*?이에요: (.+)$", re.M)  # 한 줄 근거 (2026-12-23, 원문은 근거 카드)
_BOLD = re.compile(r"\*\*(.+?)\*\*")
_RECORD_HEAD = re.compile(r"^\*\*(\d{4}년 \d{1,2}월 \d{1,2}일)에 받은 약\*\*\s*$", re.M)
_RECORD_ITEM = re.compile(r"^- \*\*(.+?)\*\*( · 마약류)?", re.M)


def compact_code_lists(text: str) -> str:
    """AI에게 넘기는 대화 기록에서 코드가 붙인 목록을 한 줄로 줄인다 (화면·DB의 답은 그대로).

    목록을 그대로 넘기면 다음 답에서 AI가 그 모양을 흉내 내 근거 목록을 또 쓰거나 앞 답을 되풀이했다
    (2026-12-22 실측 chat-1535: t-throat·t-rash·t-sashimi). 통째로 빼면 '그중에 마약류는?'·'그중 위에 부담이 덜한 건?'에서
    어느 약인지 모르므로 약 이름은 남긴다 — 내 기록 답은 AI 글에 약 이름이 없고 목록에만 있다.
    """
    head = _EVIDENCE_HEAD.search(text)
    if head:
        rest = text[head.start() :]
        line = _EVIDENCE_LINE.match(rest)
        names = list(dict.fromkeys(_BOLD.findall(line.group(1)) if line else _EVIDENCE_ITEM.findall(rest)))
        tail = f"[앞 답에서 보여 준 약: {', '.join(names)}]" if names else ""
        text = (text[: head.start()].rstrip() + "\n\n" + tail).strip()
    first = _RECORD_HEAD.search(text)
    if first:
        heads = list(_RECORD_HEAD.finditer(text))
        days = []
        for i, h in enumerate(heads):
            block = text[h.end() : heads[i + 1].start() if i + 1 < len(heads) else len(text)]
            items = [name + ("(마약류)" if narcotic else "") for name, narcotic in _RECORD_ITEM.findall(block)]
            if items:
                days.append(f"{h.group(1)}: {', '.join(items)}")
        tail = f"[앞 답에서 보여 준 내 약 — {' / '.join(days)}]" if days else ""
        text = (text[: first.start()].rstrip() + "\n\n" + tail).strip()
    return text
