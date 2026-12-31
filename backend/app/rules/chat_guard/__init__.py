"""채팅 안전 규칙 (F07).

응급으로 보이는 표현이 있으면 AI에게 넘기지 않고 고정 안내 문구를 돌려준다.
판정은 이 규칙이 하고, AI는 판정하지 않는다. 아래 표현 목록은 예시이며 계속 보완한다.
FastAPI·DB에 의존하지 않는 순수 함수만 둔다.

모듈: text · safety · tone · lists · audience · grounding · patient · overview_cells · overview · interactions · food. 바깥 코드는 지금처럼 `from app.rules.chat_guard import …`로 쓴다 (모든 이름을 여기서 다시 내보냄).
새 규칙은 맞는 모듈에 넣고 아래 목록에 이름을 더한다. 모듈은 앞 모듈만 import한다 (돌아가며 import하지 않게)."""

from app.rules.chat_guard.text import (  # noqa: F401
    _has_batchim,
    _NAME_WORD,
    _NAME_SIMILAR,
    _plain_name,
    drug_link,
    mentions_name,
    strip_drug_links,
    compact_code_lists,
)
from app.rules.chat_guard.safety import (  # noqa: F401
    EMERGENCY_PATTERNS,
    NO_SOURCE_REPLY,
    WEB_NUMBER_REPLY,
    UNGROUNDED_REPLY,
    SUGGEST_REPLY,
    DOSE_NOTE,
    SAFETY_NOTE,
    _OVERCONFIDENT,
    _NUMBER,
    GuardResult,
    check_message,
    _number_value,
    ungrounded_numbers,
    has_overconfident_claim,
    _DOSE_AMOUNT,
    _DOSE_ADVICE_WORDS,
    is_dose_advice,
    _SENTENCE_GAP,
    _LEADING_JOIN,
    drop_leading_join,
    _drop_sentences,
    is_thought_leak,
    cut_fact_echo,
    is_fact_echo,
    GENERAL_HEALTH_NOTE,
    drop_number_sentences,
    drop_overconfident,
    drop_dose_advice,
)
from app.rules.chat_guard.tone import (  # noqa: F401
    _LIST_MARK,
    _BOLD,
    flatten_markdown,
    _ENDINGS,
    _END,
    _IPNIDA,
    _SENT_END,
    _BANMAL_IYA,
    _BANMAL_YA,
    _BANMAL_EO,
    _PLAIN_DA,
    _PLAIN_DA_TO,
    _PLAIN_MORE,
    _NOT_YA,
    _soften_banmal,
    soften_endings,
    _TOPICS,
    PARAGRAPH_MAX_SENTENCES,
    PARAGRAPH_GAP,
    sentence_topic,
    ParagraphBreaker,
    paragraphize,
)
from app.rules.chat_guard.lists import (  # noqa: F401
    SUMMARY_TOPICS,
    SUMMARY_LIST_ITEMS,
    SUMMARY_CONSULT,
    _LIST_TAIL,
    _AFTER_DEUNG,
    _PERSON_END,
    _CLAUSE_DONE,
    _PAREN_TEXT,
    _split_outside_parens,
    _shorten_list,
    summarize,
    _NO_SPACE,
)
from app.rules.chat_guard.audience import (  # noqa: F401
    _VET_PAIRS,
    _VET_SINGLE,
    ANIMAL_WORDS,
    plain_shock,
    to_vet_voice,
    RX_STOP,
    no_self_stop,
    _topic_particle,
    missing_drug_note,
)
from app.rules.chat_guard.grounding import (  # noqa: F401
    UNVERIFIED_NOTE,
    _LIST_MIN_ITEMS,
    _ITEM_END,
    _CLAUSE_END,
    _list_items,
    _BEFORE_HEAD,
    _item_pattern,
    _remove_items,
)
from app.rules.chat_guard.patient import (  # noqa: F401
    CLINICIAN_NOTE,
    _PATIENT_REWRITES,
    _CLINICIAN_ONLY,
    to_patient_voice,
)
from app.rules.chat_guard.overview_cells import (  # noqa: F401
    OVERVIEW_LABELS,
    OVERVIEW_LINE,
    OVERVIEW_MIN_LINES,
    _plain,
    _NOT_SYMPTOM,
    _grounded_phrase,
    _person,
    _person_pieces,
    _usage,
    _terms,
)
from app.rules.chat_guard.overview import (  # noqa: F401
    compose_overview,
    _topic_josa,
)
from app.rules.chat_guard.interactions import (  # noqa: F401
    _NO_WARNING,
    interaction_warning,
    ensure_warnings,
)
from app.rules.chat_guard.food import (  # noqa: F401
    FOOD_WORDS,
)
