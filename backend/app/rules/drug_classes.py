"""약 분류 사전과 병용 질문 안전망 (표준 라이브러리만 쓴다).

식약처 설명서는 같이 조심할 약을 이름 대신 분류로 적는 경우가 많다
(아스피린 설명서: '항응고제, 혈전용해제, 다른 혈소판응집억제제, …를 복용하는 사람은 상의').
그래서 '와파린이랑 아스피린 같이 먹어도 돼?'에서 AI가 와파린 이야기를 빠뜨리면 규칙이 설명서의 그 대목을 찾아 붙인다.
분류는 의료 판단이라 AI가 아니라 이 사전이 정한다. 사전에 없는 약은 아무것도 붙이지 않는다.
"""

import re

# 설명서에 쓰는 분류 낱말 → 그 분류의 성분·대표 제품명 (질문에 이 이름이 있으면 그 분류로 본다)
DRUG_CLASSES: dict[str, tuple[str, ...]] = {
    "항응고제": ("와파린", "쿠마딘", "리바록사반", "자렐토", "아픽사반", "엘리퀴스", "에독사반", "릭시아나", "다비가트란", "프라닥사", "헤파린"),
    "혈소판응집억제제": ("아스피린", "클로피도그렐", "플라빅스", "티클로피딘", "실로스타졸", "프레탈", "프라수그렐", "에피언트", "티카그렐러", "브릴린타"),
    "비스테로이드성 소염진통제": (
        "이부프로펜", "부루펜", "덱시부프로펜", "나프록센", "탁센", "록소프로펜", "록소닌", "디클로페낙", "멜록시캄",
        "셀레콕시브", "쎄레브렉스", "아세클로페낙", "에어탈", "아스피린",
    ),
}
# 설명서가 같은 분류를 달리 적는 말
_CLASS_WORDS: dict[str, tuple[str, ...]] = {
    "항응고제": ("항응고제", "항응고약", "혈액응고저지제", "쿠마린계"),
    "혈소판응집억제제": ("혈소판응집억제제", "항혈소판제", "혈소판 응집 억제제"),
    "비스테로이드성 소염진통제": ("비스테로이드성 소염진통제", "비스테로이드성 항염증", "NSAID"),
}

# 같이 먹는 것을 묻는 말
_TOGETHER = re.compile(r"같이|함께|병용|랑\s|하고\s|이랑")
# 설명서 항목 줄 ('- 상호작용: …'). 같이 조심할 약은 상호작용·주의사항에 적힌다
_SECTION = re.compile(r"^-\s*([^:\n]{1,12})\s*:\s*")
_LABEL_HEAD = re.compile(r"^\[[^\]]+\]\s*(.+?)\s*\(")
_SENTENCE = re.compile(r"(?<=[.。])\s+|\n+")
_BLEEDING = re.compile(r"출혈")

CAUTION_NOTE = "같이 드시기 전에 꼭 의사나 약사와 상의하세요."


def _has_batchim(ch: str) -> bool:
    return "가" <= ch <= "힣" and (ord(ch) - 0xAC00) % 28 != 0


def _ida(word: str) -> str:
    """'항응고제예요', '소염진통제예요' / 받침 있으면 '이에요'."""
    return word + ("이에요" if _has_batchim(word[-1]) else "예요")


def asked_drugs(question: str) -> list[tuple[str, str]]:
    """질문에 나온 (약 이름, 분류). 사전에 있는 이름만, 질문에 나온 순서대로."""
    found: list[tuple[int, str, str]] = []
    for cls, names in DRUG_CLASSES.items():
        for name in names:
            pos = question.find(name)
            if pos >= 0:
                found.append((pos, name, cls))
    found.sort()
    return [(name, cls) for _, name, cls in found]


def _label_lines(context: str):
    """(설명서 제품명, 항목 이름, 문장)을 차례로 낸다. 상호작용·주의사항 항목만."""
    product, section = "", ""
    for line in context.splitlines():
        if m := _LABEL_HEAD.match(line):
            product, section = m.group(1), ""
            continue
        if m := _SECTION.match(line):
            section = m.group(1).replace(" ", "")
            line = line[m.end():]
        if section not in ("상호작용", "주의사항"):
            continue
        for sentence in _SENTENCE.split(line):
            if sentence.strip():
                yield product, sentence.strip()


def _excerpt(sentence: str, word: str) -> str:
    """긴 나열 문장에서 그 낱말 앞뒤만 남긴다 (설명서 원문 그대로, 앞뒤는 '…')."""
    i = sentence.find(word)
    start, end = max(0, i - 30), min(len(sentence), i + len(word) + 40)
    return ("…" if start else "") + sentence[start:end].strip() + ("…" if end < len(sentence) else "")


def ensure_interaction_caution(reply: str, question: str, context: str) -> tuple[str, bool]:
    """병용 질문인데 AI 답에 상대 약 이야기가 없으면, 설명서에서 그 약(또는 그 분류)이 적힌 대목을 원문으로 앞에 붙인다.

    '출혈' 같은 결과는 그 대목에 적혀 있을 때만 말한다. 사전에 없는 약이거나 설명서에서 못 찾으면 그대로. (답, 붙였는지).
    """
    drugs = asked_drugs(question)
    if len({n for n, _ in drugs}) < 2 or not _TOGETHER.search(question):
        return reply, False
    notes: list[str] = []
    done: set[str] = set()  # 아스피린처럼 분류가 둘인 약도 안내는 한 번
    for name, cls in drugs:
        if name in reply or name in done:
            continue
        words = (name, *_CLASS_WORDS[cls])
        for product, sentence in _label_lines(context):
            # 이 약 자신의 설명서는 건너뛴다 (아스피린 설명서의 '다른 혈소판응집억제제'를 아스피린 이야기로 읽지 않게)
            if name in product or any(n in product for n in DRUG_CLASSES[cls] if n in question):
                continue
            word = next((w for w in words if w in sentence), None)
            if not word:
                continue
            note = f"{product} 설명서의 같이 먹을 때 주의에 '{_excerpt(sentence, word)}'라고 적혀 있어요."
            if word != name:
                note += f" {name}{'은' if _has_batchim(name[-1]) else '는'} {_ida(cls)}."
            if _BLEEDING.search(sentence):
                note += " 설명서에는 함께 쓰면 출혈이 늘 수 있다고 적혀 있어요."
            notes.append(note)
            done.add(name)
            break
    if not notes:
        return reply, False
    return "\n\n".join([*notes, CAUTION_NOTE, reply] if reply else [*notes, CAUTION_NOTE]), True
