"""의사용 설명서 문장을 환자에게 하는 말로 바꾼다 (투여 → 복용, 바꿀 수 없는 문장은 뺌)."""

import re

from app.rules.chat_guard.safety import _SENTENCE_GAP
from app.rules.chat_guard.grounding import _list_items, _remove_items


# 의사용 문장 → 환자에게 하는 말. 식약처 허가정보는 의사·약사가 읽는 글이라 AI가 '투여해야 해요', '충분히 설명해야 해요'처럼
# 의사가 할 일을 사용자에게 그대로 옮긴다. 뜻이 분명한 표현은 바꾸고, 바꿀 수 없는 의사용 문장은 뺀다.
CLINICIAN_NOTE = "이 약을 쓰는 방법은 처방한 의사나 약사의 안내를 따르세요."
_PATIENT_REWRITES: tuple[tuple[re.Pattern[str], str], ...] = (
    # '~나타나면 투여를 중지하고 적절한 처치를 해요' → 스스로 끊으라고 하지 않고 알리라고 한다
    (re.compile(r"(나타나면|생기면|있으면)\s*,?\s*(?:바로\s*)?투여를\s*중[지단][^.!?]*"), r"\1 바로 의사나 약사에게 알리세요"),
    # '~ 환자에게는 투여하면 안 돼요' → '~ 분은 이 약을 복용하면 안 돼요'
    (
        re.compile(r"\s*환자(?:에게는|에게|는|의\s*경우에는)?\s*투여하(?:면\s*안\s*(?:돼요|됩니다|된다)|지\s*(?:말아야|않아야)\s*(?:해요|합니다|한다)|지\s*마세요)"),
        r" 분은 이 약을 복용하면 안 돼요",
    ),
    # '~ 환자에게는 신중히 투여해야 해요' → '~ 분은 복용 전에 의사나 약사에게 꼭 알리세요'
    (
        re.compile(r"\s*환자(?:에게는|에게|는|의\s*경우에는)?\s*신중(?:히|하게)\s*투여(?:해야\s*(?:해요|합니다|한다)|한다|하세요|해요)"),
        r" 분은 복용 전에 의사나 약사에게 꼭 알리세요",
    ),
    # 병용 표현: '~와 병용투여를 권고하지 않아요' → '~와 함께 복용하지 않는 것이 좋아요', '병용투여하지 말 것' → '함께 복용하면 안 돼요'
    # (실측: 엘리퀴스 병용 질문의 핵심 문장 '…강력한 저해제와 병용투여를 권고하지 않습니다'가 '투여' 때문에 통째로 빠짐)
    (re.compile(r"병용\s*투여(?:를|는)?\s*권(?:고|장)하지\s*않(?:아요|습니다|는다|음)"), "함께 복용하지 않는 것이 좋아요"),
    (re.compile(r"병용\s*투여하(?:지\s*(?:않아야|말아야)\s*(?:해요|합니다|한다)|지\s*말\s*것|면\s*안\s*(?:돼요|됩니다|된다))"), "함께 복용하면 안 돼요"),
    (re.compile(r"병용\s*투여\s*(?:시|할\s*때|하면)"), "함께 복용하면"),
    (re.compile(r"병용\s*투여"), "함께 복용"),
    # '경구투여' = 먹는다 ('취침 바로 직전에 경구투여하며' → '복용하며', '경구투여해야' → '복용해야'). 실측 LFM3: 졸피뎀 먹는 때를 말한 문장이 '투여' 때문에 빠짐
    (re.compile(r"경구\s*투여"), "복용"),
    # '~있으므로 주의깊게 관찰해야 해요' / '~약물이 아니므로 충분히 설명해야 해요' → 앞부분만 남긴다
    (re.compile(r"있(?:으므로|으니까?|기\s*때문에)\s*,?\s*[^.!?]*?(?:관찰|처치|설명해야|설명한다|설명해요|설명할\s*필요)[^.!?]*"), "있어요"),
    (re.compile(r"아니(?:므로|니까?|기\s*때문에)\s*,?\s*[^.!?]*?(?:관찰|처치|설명해야|설명한다|설명해요|설명할\s*필요)[^.!?]*"), "아니에요"),
)
# 바꾸고 나서도 남아 있으면 의사가 할 일을 말하는 문장이다
_CLINICIAN_ONLY = re.compile(r"투여|처치|관찰해|관찰한다|설명해야|설명할\s*필요|감량|관리\s*하에|용량을\s*조절")


def to_patient_voice(sentence: str) -> str | None:
    """의사용 문장을 환자에게 하는 말로 바꾼다. 바꿀 수 없는 의사용 문장이면 None (빼야 함).

    의사용 말이 나열 항목 안에만 있으면 그 항목만 뗀다
    (실측: 메토트렉세이트 부작용 23개 나열의 마지막 '수막강투여 후 급성 폐부종'의 '투여' 때문에 문장째 빠져 답이 안내 두 줄만 남음).
    """
    for pattern, repl in _PATIENT_REWRITES:
        sentence = pattern.sub(repl, sentence)
    if not _CLINICIAN_ONLY.search(sentence):
        return sentence
    items = _list_items(sentence)
    bad = [item for item in items if _CLINICIAN_ONLY.search(item)]
    if bad and len(bad) * 2 <= len(items):
        out = _remove_items(sentence, bad)
        if out and not _CLINICIAN_ONLY.search(out):
            return out
    return None


def patient_voice(reply: str) -> tuple[str, bool]:
    """답변 전체의 의사용 문장을 바꾸거나 뺀다. (바뀐 답변, 뺀 문장이 있는지)."""
    parts = _SENTENCE_GAP.split(reply)
    kept: list[str] = []
    dropped = False
    for i in range(0, len(parts), 2):
        sentence, gap = parts[i], parts[i + 1] if i + 1 < len(parts) else ""
        changed = to_patient_voice(sentence)
        if changed is None:
            dropped = True
            continue
        kept.append(changed + gap)
    return "".join(kept).strip(), dropped
