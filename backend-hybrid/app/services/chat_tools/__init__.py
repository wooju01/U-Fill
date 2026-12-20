"""F07 AI 채팅 에이전트가 쓰는 도구.

도구는 기존 기능(검색·식약처 약 설명서·백과사전·내 약·DUR 규칙)을 그대로 부르고,
결과를 AI가 읽을 글(observation)로 바꾼다. 어떤 도구를 어떤 순서로 부를지는 에이전트(services/chat/)가 정한다.
판정(병용금기·효능군 중복)은 rules/가 하고, AI는 그 결과를 설명만 한다.
FastAPI·DB에 의존하지 않는다 — 필요한 것은 ToolContext로 받는다.

모듈: base · labels · our_drugs · records · interactions · symptom · registry. 바깥 코드는 지금처럼 `from app.services.chat_tools import …`로 쓴다 (모든 이름을 여기서 다시 내보냄).
테스트에서 함수를 바꿔 끼울 때는 그 함수가 있는 모듈을 바꿔야 한다."""

from app.rules.chat_guard import FOOD_WORDS  # noqa: F401
from app.services.chat_tools.base import (  # noqa: F401
    ToolContext,
    ToolResult,
    _ANIMAL_WORDS,
    _NAME_POOL,
)
from app.services.chat_tools.labels import (  # noqa: F401
    _TOPICS,
    _DEFAULT_TOPICS,
    _SECTION_LIMIT,
    _OVERVIEW_LIMITS,
    _COMPACT_TOPICS,
    _OVERVIEW_ITEM,
    asked_topics,
    _topics,
    _TOPIC_EVIDENCE,
    _NO_SECTION_LINE,
    missing_topics,
    _ITEM_START,
    _ENGLISH_NOTE,
    _ITEM_BREAK,
    compact_items,
    shorten,
    _section_lines,
    _label_result,
    lookup_drug_label,
    search_encyclopedia,
)
from app.services.chat_tools.our_drugs import (  # noqa: F401
    _mentions,
    _BASIC_REST,
    _ASKED_FORM,
    asked_form,
    _rank,
    _find_drugs,
    has_our_drug,
    long_drug_match,
    solid_our_drug,
    _drug_section,
    _our_drug_result,
    search_our_drugs,
)
from app.services.chat_tools.records import (  # noqa: F401
    get_my_meds,
    _DAY_RE,
    _parse_day,
    _DATE_PATTERNS,
    _parse_dates,
    _RECORD_DATES_LIMIT,
    list_my_record_dates,
    _med_record_line,
    _visit_record_line,
    _RECORD_DATES_QUERY_LIMIT,
    get_my_records_by_dates,
    get_my_records,
)
from app.services.chat_tools.interactions import (  # noqa: F401
    _MY_MEDS_WORDS,
    _named,
    _my_drugs,
    _TABOO_REASON_MAX,
    _TABOO_LIST_MAX,
    _squash,
    _taboo_matches,
    _real_taboos,
    _taboo_hits,
    _taboo_list,
    check_interactions,
)
from app.services.chat_tools.symptom import (  # noqa: F401
    find_drugs_by_symptom,
)
from app.services.chat_tools.registry import (  # noqa: F401
    Tool,
    TOOLS,
    DB_TOOLS,
    run_tool,
    SEARCH_CHAIN,
    NO_TOOL,
    ANSWER,
)
