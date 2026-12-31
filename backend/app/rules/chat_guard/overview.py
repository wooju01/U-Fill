"""항목별 정리: 칸을 줄로 만들고(compose_overview), 항목별 정리 답을 요약한다."""


from app.rules.chat_guard.text import _has_batchim
from app.rules.chat_guard.safety import _SENTENCE_GAP


def _first_sentence(value: str) -> str:
    return _SENTENCE_GAP.split(value)[0].strip()


def _topic_josa(word: str) -> str:
    return "은" if word and "가" <= word[-1] <= "힣" and _has_batchim(word[-1]) else "는"


