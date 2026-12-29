"""내 정보 날짜 목록·날짜별 조회 도구. 모델이 날짜를 고르고 그날 약·진찰·메모를 불러온다."""

from datetime import datetime, timezone

from app.repositories.care_visits import InMemoryCareVisitsRepository
from app.repositories.date_memos import InMemoryDateMemosRepository
from app.repositories.medications import InMemoryMedicationsRepository
from app.schemas.care_visits import CareVisit
from app.schemas.date_memos import DateMemo
from app.schemas.medications import Medication
from app.services.chat import _ONCE_TOOLS
from app.services.chat_tools import (
    DB_TOOLS,
    TOOLS,
    ToolContext,
    get_my_records_by_dates,
    list_my_record_dates,
)


def _now():
    return datetime.now(timezone.utc)


def _med(med_id, profile, day, name="무코스타정", **over):
    base = {
        "id": med_id, "user_id": profile, "drug_id": None, "origin": "외래",
        "drug_name": name, "time_slots": [], "memo": None,
        "dispense_date": day, "prescriber": "하늘병원", "dispenser": "하늘후문약국",
        "product_name": name, "efficacy_class": "", "ingredient_text": "",
        "item_code": "", "unit": "", "dose_once": "1", "doses_daily": "2",
        "days_total": "7", "row_hash": f"hash-m-{med_id}", "created_at": _now(),
    }
    base.update(over)
    return Medication(**base)


def _visit(visit_id, profile, day, disease="발바닥근막섬유종증", **over):
    base = {
        "id": visit_id, "user_id": profile, "visit_date": day,
        "institution": "하늘병원", "department": "재활의학과", "visit_type": "외래",
        "disease_code": "M722", "disease_name": disease, "visit_days": "1",
        "total_cost": "39,790", "benefit_amount": "23,890", "self_cost": "15,900",
        "row_hash": f"hash-v-{visit_id}", "created_at": _now(),
    }
    base.update(over)
    return CareVisit(**base)


def _memo(memo_id, profile, day, text="다음에 재진"):
    return DateMemo(id=memo_id, user_id=profile, memo_date=day, text=text, created_at=_now())


def _ctx(lookup="1", search_text="", question=""):
    meds = InMemoryMedicationsRepository([
        _med(1, "1", "20260725"),
        _med(2, "1", "20260725", name="에어탈정"),
        _med(3, "1", "20260720", name="에어탈정"),
        _med(4, "other", "20260725"),
    ])
    visits = InMemoryCareVisitsRepository([
        _visit(1, "1", "20260725"),
        _visit(2, "other", "20260725"),
    ])
    memos = InMemoryDateMemosRepository([_memo(1, "1", "20260720")])
    return ToolContext(
        retriever=None, web=None, label=None, client=None, my_meds=meds,
        care_visits=visits, date_memos=memos, user_id=lookup,
        search_text=search_text, query_vector=[], question=question, last_question=question,
    )


def test_lists_dates_desc_with_counts():
    body = list_my_record_dates(_ctx()).observation
    assert body.startswith("[내 기록 날짜]")
    assert "- 2026년 7월 25일 (20260725): 약 2개 · 진찰 1개" in body
    assert "- 2026년 7월 20일 (20260720): 약 1개 · 메모 있음" in body
    assert body.index("20260725") < body.index("20260720")
    # 남의 기록은 안 섞인다
    assert "약 3개" not in body


def test_lists_dates_empty_and_login():
    assert "없습니다" in list_my_record_dates(_ctx(lookup="empty")).observation
    assert "로그인" in list_my_record_dates(_ctx(lookup="")).observation
    assert "로그인" in get_my_records_by_dates(_ctx(lookup="", search_text="20260725")).observation


def test_records_by_plain_date():
    body = get_my_records_by_dates(_ctx(search_text="20260725")).observation
    assert "(20260725)]" in body
    assert "- 약: 무코스타정" in body and "- 약: 에어탈정" in body
    assert "- 진찰: 발바닥근막섬유종증" in body
    assert "20260720" not in body


def test_records_by_dash_and_korean_dates():
    assert "(20260725)]" in get_my_records_by_dates(_ctx(search_text="2026-07-25")).observation
    assert "(20260725)]" in get_my_records_by_dates(_ctx(search_text="2026년 7월 25일")).observation
    # 없는 날짜는 없는 대로 말한다
    assert "- 기록 없음" in get_my_records_by_dates(_ctx(search_text="20260726")).observation
    # 날짜가 없으면 약을 받은 최근 날짜를 보여 준다 ('언제 먹은 약이야?')
    body = get_my_records_by_dates(_ctx(search_text="타이레놀")).observation
    assert body.startswith("(날짜를 말하지 않아") and "(20260725)]" in body
    # 말도 안 되는 날짜는 날짜로 보지 않는다 (날짜가 없을 때처럼 최근 날짜를 보여 줌)
    assert get_my_records_by_dates(_ctx(search_text="2026-13-40")).observation.startswith("(날짜를 말하지 않아")


def test_records_include_memo_and_several_dates():
    body = get_my_records_by_dates(_ctx(search_text="20260720 20260725")).observation
    assert "- 메모: 다음에 재진" in body
    assert "(20260720)]" in body and "(20260725)]" in body


def test_tools_registered_with_db_lock_and_once():
    # 실험: 내 정보 도구는 하나 (AI는 '내 이야기인가'만 고른다)
    assert TOOLS["get_my_records"].label == "내 약·내 기록"
    assert not {"get_my_meds", "list_my_record_dates", "get_my_records_by_dates"} & set(TOOLS)
    assert "get_my_records" in DB_TOOLS and "get_my_records" in _ONCE_TOOLS


def test_record_dates_pass_number_check():
    """AI가 '7월 25일'로 써도 숫자 검사가 문장을 빼지 않는다 (근거에 8자리만 있으면 2026·7·25가 다 걸렸음)."""
    from app.rules.chat_guard import ungrounded_numbers

    body = list_my_record_dates(_ctx()).observation
    assert ungrounded_numbers("가장 최근 기록은 2026년 7월 25일이에요. 약 2개를 받았어요.", body) == ()


def test_my_meds_splits_current_and_past():
    """내 약 도구: 오늘 먹는 약과 지난 약(날짜별로 묶음, 최근 3일)을 나누고 날짜를 읽는 모양으로 적는다."""
    from datetime import date, timedelta
    from types import SimpleNamespace

    from app.services.chat_tools import get_my_meds

    today = date.today()

    def med(name, day, days="", slots=()):
        return SimpleNamespace(drug_name=name, product_name="", dispense_date=day, days_total=days,
                               time_slots=list(slots), memo=None, dose_once="", doses_daily="")

    recent = (today - timedelta(days=1)).strftime("%Y%m%d")
    meds = [
        med("타론캡슐(티로프라미드염산염)_(0.1g/1캡슐)", recent, "7"),
        med("직접약", "", "", ["아침"]),
    ] + [med(f"옛약{i}", f"2020010{i}", "3") for i in range(1, 6)]
    repo = SimpleNamespace(list=lambda _pid: meds)
    body = get_my_meds(SimpleNamespace(user_id="1", my_meds=repo, my_drugs={})).observation
    assert body.startswith("[지금 먹는 약 · 2개]")
    # 괄호 속 성분·규격은 뺀다 (사용자 요청: 잘 보이게)
    assert "- 타론캡슐 (" in body and "티로프라미드" not in body and "0.1g" not in body and "_(" not in body
    assert "- 2020년 1월 5일 (20200105) 조제: 옛약5" in body
    assert "옛약1" not in body and "그 전 2일치" in body


def test_copied_record_lines_are_dropped():
    from app.rules.chat_guard import strip_tool_echo

    assert strip_tool_echo("타론캡슐_(0.1g/1캡슐): 조제일 20260613 무코레바정: 조제일 20260613") == ""
    # 날짜별 결과 줄은 버리지 않고 사람 말로 고친다 (실측 LFM3: 줄째 빠져 약 목록이 사라짐)
    assert strip_tool_echo("- 2026년 6월 13일 (20260613) 조제: 타론캡슐 / 무코레바정") == "- 2026년 6월 13일에 받은 약: 타론캡슐, 무코레바정"
    assert strip_tool_echo("6월 13일에 받은 약은 타론캡슐이에요.") != ""


def test_record_hints():
    """'지금 먹는 약'·날짜를 적은 질문은 내 정보 도구를 힌트로 준다."""
    from app.services.chat.plan import keyword_hints

    assert keyword_hints("지금 먹는 약은 뭐야?") == ["get_my_records"]
    assert keyword_hints("최근에 먹은 약 알려줘") == ["get_my_records"]
    assert keyword_hints("최근에 내가 먹은 약은 뭐야?") == ["get_my_records"]
    assert keyword_hints("2026년 6월 13일에 복용한거 약 목록 알려줘") == ["get_my_records"]
    assert keyword_hints("타이레놀 부작용 알려줘") == []


def test_my_meds_adds_efficacy_from_our_db():
    """내 약에 약 번호가 있으면 우리 약 데이터의 효능 첫 문장을 붙인다 (DB만, 식약처는 부르지 않음)."""
    from types import SimpleNamespace

    from app.services.chat_tools import get_my_meds

    section = SimpleNamespace(section_type="효능", body="이 약은 위장운동조절에 사용합니다. 두 번째 문장.")
    drugs = SimpleNamespace(get_drug=lambda i: SimpleNamespace(sections=[section]) if i == 7 else None)
    meds = [
        SimpleNamespace(drug_name="타론캡슐", product_name="", dispense_date="", days_total="", time_slots=[],
                        memo=None, dose_once="", doses_daily="", drug_id=7),
        SimpleNamespace(drug_name="직접약", product_name="", dispense_date="", days_total="", time_slots=[],
                        memo=None, dose_once="", doses_daily="", drug_id=None),
    ]
    ctx = SimpleNamespace(user_id="1", my_meds=SimpleNamespace(list=lambda _p: meds), drug_repo=drugs, my_drugs={})
    body = get_my_meds(ctx).observation
    assert "- 타론캡슐 (효능: 위장운동조절)" in body
    # 답 아래에 붙일 목록: 줄마다 약 하나 + 효능
    # 우리 약 데이터의 번호를 알면 이름을 링크로 (화면이 누르면 약 상세 창), 번호가 없으면 이름 그대로
    assert "- **[타론캡슐](drug:7)** — 위장운동조절" in get_my_meds(ctx).appendix
    assert "두 번째" not in body and "- 직접약" in body and "직접약 (효능" not in body


def test_short_and_yearless_dates():
    """'26년 6월 13일'·연도 없는 '6월 13일'도 날짜로 읽고, 근거에 그 날이 있으면 숫자 검사를 통과한다."""
    from datetime import date

    from app.rules.chat_guard import ungrounded_numbers
    from app.services.chat_tools.records import _parse_dates

    assert _parse_dates("26년 6월 13일에 받은 약") == ["20260613"]
    md = _parse_dates("1월 1일 약")[0]
    assert md.endswith("0101") and int(md[:4]) <= date.today().year
    ctx = "[2026년 6월 13일 (20260613)]\n- 약: 타론캡슐 (1일 3회 7일분)"
    assert ungrounded_numbers("26년 6월 13일에 받은 약은 타론캡슐이에요.", ctx) == ()
    assert ungrounded_numbers("26년 6월 14일에 받았어요.", ctx) == ("26", "14")
    assert ungrounded_numbers("1일 5회 드세요.", ctx) == ("5",)



def test_stray_asterisks_are_removed():
    """기울임 '*…*'과 짝을 잃은 별표를 지운다 (굵은 글씨·목록 정리는 그대로)."""
    from app.rules.chat_guard import flatten_markdown

    assert flatten_markdown("*설명서에는 약 이름이 적혀 있어요.* 타론캡슐이에요.") == "설명서에는 약 이름이 적혀 있어요. 타론캡슐이에요."
    assert flatten_markdown("**타론캡슐**은 위장약이에요.") == "타론캡슐은 위장약이에요."
    assert flatten_markdown("* 타론캡슐\n* 무코레바정") == "타론캡슐, 무코레바정."


def test_record_answers_drop_ungrounded_topics():
    """내 약 자료만 있는데 부작용·임신·상호작용·설명서 이야기를 하면 그 문장을 뺀다. 식약처 자료에 있으면 그대로."""
    from app.rules.chat_guard import drop_record_topic_claims, strip_tool_echo

    ctx = "[지금 먹는 약 · 0개]\n- 오늘이 복용 기간인 약은 없어요\n[지난 약 · 약을 받은 날 4일 중 최근 3일]\n- 2026년 6월 13일 (20260613) 조제: 타론캡슐 — 효능: 위장운동조절에 사용합니다."
    reply = "현재 복용 중인 약은 없어요. 주요 부작용으로는 소화기 관련 증상이 있어요. 임신 중인 분은 주의가 필요해요. 의사나 약사와 상담하세요."
    kept, dropped = drop_record_topic_claims(reply, ctx)
    assert dropped and kept == "현재 복용 중인 약은 없어요. 의사나 약사와 상담하세요."
    assert drop_record_topic_claims(reply, ctx + "\n[식약처 e약은요] 타론캡슐 부작용: 구역")[0].count("부작용") == 1
    assert drop_record_topic_claims(reply, "[식약처 e약은요] 타론캡슐")[1] is False
    # 머리줄을 옮겨 적어도 이름표째 떨어진다
    assert strip_tool_echo("[지금 먹는 약 · 0개] 오늘이 복용 기간인 약은 없어요.") == "오늘이 복용 기간인 약은 없어요."



def test_list_lines_close_before_next_sentence():
    """목록 줄을 이을 때 항목은 쉼표·마지막은 마침표로 닫아, 다음 문장과 한 문장이 되어 나열 검사에 빠지지 않게 한다."""
    from app.rules.chat_guard import drop_ungrounded_lists, flatten_markdown

    ctx = "[지난 약 · 약을 받은 날 2일 중 최근 2일]\n- 2026년 6월 11일 (20260611) 조제: 타론캡슐 / 슈다페드정 (효능: 다음 질환에 의한 비충혈 완화 — 감기, 부비동염, 상기도 알레르기)"
    raw = "최근에 받은 약은 다음과 같아요.\n- 타론캡슐\n- 슈다페드정 (효능: 다음 질환에 의한 비충혈 완화 — 감기, 부비동염, 상기도 알레르기)\n더 궁금하면 물어보세요."
    flat = flatten_markdown(raw)
    assert flat == "최근에 받은 약은 다음과 같아요. 타론캡슐, 슈다페드정 (효능: 다음 질환에 의한 비충혈 완화 — 감기, 부비동염, 상기도 알레르기). 더 궁금하면 물어보세요."
    assert drop_ungrounded_lists(flat, ctx) == (flat, False)


def test_copied_rule_note_is_not_repeated():
    """AI가 앞 답의 규칙 안내를 베껴 쓰면 그 문장은 빼고, 끝에 붙는 안내 하나만 남는다 (실측 LFM3)."""
    from app.services.chat.reply import _filler

    assert _filler("찾은 자료에서 확인되지 않은 내용은 뺐어요.")
    assert not _filler("6월 13일에 받은 약은 타론캡슐이에요.")


def test_copied_record_lines_survive_streaming():
    """AI가 날짜별 결과 줄을 그대로 옮겨도 약 목록이 빠지지 않고, 앞 답의 안내를 베낀 문장은 빠진다 (실측 LFM3). 결과 줄은 고치지 않는다."""
    from app.providers.llm.base import LLMProvider
    from app.services.chat.reply import _stream_reply

    class _Copying(LLMProvider):
        def chat(self, system, turns):
            return ""

        def chat_json(self, system, turns, schema, max_tokens=None):
            return {}

        def chat_stream(self, system, turns):
            yield "최근에 받은 약은 다음과 같아요.\n"
            yield "- 2026년 6월 13일 (20260613) 조제: 타론캡슐 (효능: 위장운동조절에 사용합니다.) / 무코레바정\n"
            yield "찾은 자료에서 확인되지 않은 내용은 뺐어요.\n"

    context = "[날짜별 내 기록 조회]\n- 2026년 6월 13일 (20260613) 조제: 타론캡슐 (효능: 위장운동조절에 사용합니다.) / 무코레바정"
    stream = _stream_reply(_Copying(), "", [], context)
    try:
        while True:
            next(stream)
    except StopIteration as end:
        text, blocked, flags = end.value
    assert not blocked and not flags
    # 2026-12-16부터 옮겨 적은 결과 줄은 고치지 않고 그대로 둔다 (목록이 빠지지 않는 것만 확인)
    assert "타론캡슐" in text and "무코레바정" in text
    assert "확인되지 않은" not in text


def test_one_record_tool_picks_what_to_show():
    """내 약·내 기록 도구 하나가 질문을 보고 날짜별 기록·날짜 목록·최근 기록·내 약 목록 중에서 고른다."""
    from app.services.chat_tools import get_my_records

    assert "(20260725)]" in get_my_records(_ctx(search_text="2026년 7월 25일")).observation
    assert get_my_records(_ctx(search_text="", question="내 약 언제 받았어?")).observation.startswith("[내 기록 날짜]")
    assert get_my_records(_ctx(search_text="", question="최근에 먹은 약 뭐야?")).observation.startswith("(날짜를 말하지 않아")


def test_month_only_question_shows_that_month():
    """'4월에 받은 약'처럼 달만 말하면 그 달에 기록이 있는 날들을 보여 준다 (실측: 날짜로 읽히지 않아 찾지 못함)."""
    from app.rules.chat_guard import strip_tool_echo
    from app.services.chat_tools import get_my_records
    from app.services.chat_tools.records import _month_days

    assert _month_days("4월에 받은 약은 뭐뭐가잇어?", ["20260613", "20260408", "20260417", "20250415"]) == (
        ["20260417", "20260408"],
        "2026년 4월",
    )
    assert _month_days("4월 8일에 받은약", ["20260408"]) == ([], "")
    body = get_my_records(_ctx(search_text="", question="7월에 받은 약 뭐야?")).observation
    assert body.startswith("(2026년 7월에 기록이 있는 날 2일)") and "(20260725)]" in body
    assert "기록이 없어요" in get_my_records(_ctx(search_text="", question="3월에 받은 약 뭐야?")).observation
    assert strip_tool_echo("- 약: 넥시메졸정20mg") == "- 넥시메졸정20mg"


def test_record_answers_list_every_drug():
    """내 정보 답에는 약 이름을 모두 적으라는 지시가 붙고, 나열을 5개로 줄이지 않는다 (실측 4B: '위장 관련 약이나 감기약'으로 뭉뚱그림)."""
    from app.providers.llm.base import LLMProvider
    from app.prompts.loader import load_prompts
    from app.services.chat.reply import _stream_reply

    for prompts in load_prompts().values():
        assert "attached by the code" in prompts.answer("자료", "3~5문장의", records=True)
        assert "attached by the code" not in prompts.answer("자료", "3~5문장의")

    names = ["타론캡슐", "무코레바정", "포타겔현탁액", "바실리포미스캡슐", "테라펜세미정", "모사린정", "덱시네정"]

    class _Listing(LLMProvider):
        def chat(self, system, turns):
            return ""

        def chat_stream(self, system, turns):
            yield f"6월 13일에 받은 약은 {', '.join(names)}이에요."

    context = "[내 약·내 기록]\n[2026년 6월 13일 (20260613)]\n" + "\n".join(f"- 약: {n}" for n in names)
    stream = _stream_reply(_Listing(), "", [], context, records=True)
    try:
        while True:
            next(stream)
    except StopIteration as end:
        text = end.value[0]
    assert all(n in text for n in names)


def test_repeated_question_drops_earlier_answer():
    """같은 질문을 다시 하면 앞의 같은 질문·답 짝은 AI에게 넘기지 않는다 (실측 4B: 앞 답을 글자 그대로 되풀이)."""
    from app.providers.llm.base import ChatTurn
    from app.services.chat.flow import _without_repeated_question

    turns = [
        ChatTurn("user", "내가 복용했던 약좀"),
        ChatTurn("assistant", "위장 관련 약이나 감기약이에요."),
        ChatTurn("user", "타이레놀 뭐야?"),
        ChatTurn("assistant", "해열진통제예요."),
        ChatTurn("user", "내가 복용했던  약좀"),
    ]
    kept = _without_repeated_question(turns)
    assert [t.content for t in kept] == ["타이레놀 뭐야?", "해열진통제예요.", "내가 복용했던  약좀"]


def test_record_list_is_appended_once():
    """내 약 목록은 규칙이 답 아래에 붙이고, AI가 같은 약 이름을 늘어놓은 문장은 보내지 않는다 (목록이 두 번 보이지 않게)."""
    from app.providers.llm.base import LLMProvider
    from app.services.chat.reply import _stream_reply

    class _Echo(LLMProvider):
        def chat(self, system, turns):
            return ""

        def chat_stream(self, system, turns):
            yield "최근에 위장 약을 받았어요. 타론캡슐, 무코레바정을 받았어요."

    stream = _stream_reply(_Echo(), "", [], "[내 약·내 기록]\n- 약: 타론캡슐\n- 약: 무코레바정", records=True,
                           record_names=["타론캡슐", "무코레바정"])
    try:
        while True:
            next(stream)
    except StopIteration as end:
        assert end.value[0] == "최근에 위장 약을 받았어요."


def test_short_efficacy_from_label_text():
    """설명서 효능 첫 줄을 짧게: 번호·'다음 질환에 사용할 수 있다'·괄호를 뗀다."""
    from app.services.chat_tools.records import _core_name, _short_efficacy

    # 번호 항목이 여럿이면 앞 3개까지 잇는다 (2026-12-17, 첫 항목만 남아 '위궤양'으로만 보였음)
    assert _short_efficacy("1. 위궤양\n2. 다음 질환의 위점막병변") == "위궤양, 위점막병변"
    # ':'로 끝난 줄은 다음 줄과 잇고, 항목 안의 '1) …' 번호 뒤는 뗀다
    assert _short_efficacy("다음 증상을 수반하는 알레르기 비염의 완화:\n코막힘, 재채기") == "알레르기 비염의 완화: 코막힘, 재채기"
    assert _short_efficacy("뇌전증 1) 단독요법: 만 13세 이상") == "뇌전증"
    assert _short_efficacy("1. 다음 질환에 사용할 수 있다. 중증 및 중등도의 급만성 동통(각종") == "중증 및 중등도의 급만성 동통"
    assert _short_efficacy("1. 위식도 역류질환(GERD) - 미란성 역류식도염의 치료") == "위식도 역류질환 - 미란성 역류식도염의 치료"
    assert _core_name("넥시메졸정20mg(에스오메프라졸마그네슘이수화물)") == "넥시메졸정"
    assert _core_name("도란찐주50밀리그람(트라마돌염산염)") == "도란찐주"


def test_efficacy_question_is_whole_drug_question():
    """효능(효과)만 물어도 약을 통째로 묻는 질문으로 보고 항목별로 정리한다 (실측: 졸피뎀 효과 → 한두 문장으로 끝남)."""
    from app.services.chat import is_overview
    from app.services.chat_tools.labels import _section_lines

    sections = {
        "효능": "성인에서의 불면증의 단기 치료",
        "사용법": "취침 바로 직전에 경구투여한다.",
        "부작용": "1) 졸음, 어지러움",
        "주의사항": "1) 수면보행이 나타날 수 있다.",
    }
    lines, shown = _section_lines(lambda t: sections.get(t, ""), "졸피뎀 효과는 뭐야?")
    assert shown == ["효능", "사용법", "부작용", "주의사항"]
    assert is_overview("졸피뎀 효과는 뭐야?") and is_overview("졸피뎀 효능")
    # 부작용을 콕 집어 물으면 그대로 (다른 항목을 섞지 않음)
    assert _section_lines(lambda t: sections.get(t, ""), "졸피뎀 부작용")[1] == ["부작용"]
    assert not is_overview("졸피뎀 부작용 뭐야?")


def test_drug_question_skips_visits_and_copied_visit_lines_are_dropped():
    """약을 물으면 진찰·메모를 넘기지 않고, AI가 옮겨 적은 진찰 줄은 뺀다 (실측 LFM3: '내가 먹은 약 종류좀' → '진찰 내용 양방: …')."""
    from app.rules.chat_guard import strip_tool_echo

    body = get_my_records_by_dates(_ctx(search_text="20260720 20260725", question="내가 먹은 약 종류좀")).observation
    assert "- 약: 무코스타정" in body and "진찰" not in body and "메모" not in body
    # 진찰·기록을 물었거나 약 이야기가 없으면 그대로
    assert "- 진찰: 발바닥근막섬유종증" in get_my_records_by_dates(_ctx(search_text="20260725", question="7월 25일 진찰 기록")).observation
    assert "- 메모: 다음에 재진" in get_my_records_by_dates(_ctx(search_text="20260720", question="7월 20일에 뭐 있었어?")).observation
    assert strip_tool_echo("내 약 목록 진찰 내용 양방: 상세불명 기원의 위장염 및 결장염 (내과원 외래).") == ""
    assert strip_tool_echo("양방: 목구멍의 통증 (.") == ""
    assert strip_tool_echo("4월 17일에는 목구멍 통증으로 진찰을 받으셨어요.") != ""


def test_record_answer_drops_copied_efficacies_and_hides_names():
    """AI가 목록의 효능을 옮겨 적은 문장은 빼고, 다 빠지면 규칙이 한 줄로 이끈다. AI 자료에서는 약 이름을 가린다."""
    from app.rules.chat_guard import strip_tool_echo
    from app.services.chat.flow import _hide_record_names
    from app.services.chat.reply import _efficacy_keys

    keys = _efficacy_keys(["급성 경련성 동통: 간담도산통, 여러 원인에 의한 복부산통", "위궤양"])
    assert "급성경련성동" in keys and "간담도산통" in keys and "위궤양" not in keys  # 3글자는 흔한 말과 겹쳐 보지 않음
    context = "- 약: 타론캡슐 (효능: 급성 경련성 동통)\n- 약: 무코레바정"
    hidden = _hide_record_names(context, ["타론캡슐", "무코레바정"], "내가 먹은 약 종류좀")
    assert "타론캡슐" not in hidden and "(효능: 급성 경련성 동통)" in hidden
    # 질문에 그 약 이름이 있으면 가리지 않는다
    assert _hide_record_names(context, ["타론캡슐"], "타론캡슐 언제 받았어?") == context
    assert strip_tool_echo("[2026년 6월 13일 (20260613)] 위장 약이에요.") == "위장 약이에요."


def test_drug_links_are_stripped_for_ai_and_title_links_our_drug():
    """링크는 AI에게 넘기지 않고, 항목별 정리 머리줄은 우리 약 데이터의 약이면 링크로."""
    from app.rules.chat_guard import drug_link, strip_drug_links
    from app.services.chat.overview import _overview_title

    assert drug_link("타론캡슐", 7) == "[타론캡슐](drug:7)" and drug_link("직접약", None) == "직접약"
    assert strip_drug_links("- **[타론캡슐](drug:7)** — 위장운동조절, [타이레놀]") == "- **타론캡슐** — 위장운동조절, [타이레놀]"
    context = "[식약처 e약은요] 타이레놀정500밀리그람(아세트아미노펜) (한국존슨앤드존슨)\n- 효능: 해열"
    title = _overview_title(context, {"타이레놀정500밀리그람(아세트아미노펜)": 3})
    assert title.startswith("**[타이레놀정500밀리그람(아세트아미노펜)](drug:3)** — ")
    assert _overview_title(context).startswith("**타이레놀정500밀리그람(아세트아미노펜)** — ")


def test_period_query_shows_every_day_in_range():
    """기간('작년'·'3년치')은 AI가 검색어에 날짜 범위로 적고, 코드는 그 기간의 기록을 모두 보여 준다 (2026-12-17 사용자 결정)."""
    from app.services.chat_tools import get_my_records
    from app.services.chat_tools.records import _parse_period

    assert _parse_period("2025-01-01~2025-12-31") == ("20250101", "20251231")
    assert _parse_period("2023~2026") == ("20230101", "20261231")
    assert _parse_period("2025") == ("20250101", "20251231")
    # 날짜 하나·달만 말한 것은 기간이 아니다
    assert _parse_period("2026년 6월") is None and _parse_period("2026-06-13") is None and _parse_period("26년 6월 13일") is None

    body = get_my_records(_ctx(search_text="2026-07-01~2026-07-31", question="작년에 받은 약은?")).observation
    assert body.startswith("(2026년 7월 1일부터 2026년 7월 31일까지(20260701~20260731) 기록이 있는 날 2번)")
    assert "(20260725)]" in body and "(20260720)]" in body
    # 목록이 내 정보 기록에서 왔다는 근거 카드 한 장 (2026-12-17)
    card = get_my_records(_ctx(search_text="2026-07-01~2026-07-31", question="작년에 받은 약은?")).record_sources
    assert len(card) == 1 and card[0].detail == "2026년 7월 20일 ~ 2026년 7월 25일 · 약 받은 날 2번 · 약 3개"
    # 기간 안에 기록이 없으면 없다고 말한다 (최근 기록으로 대신하지 않음)
    empty = get_my_records(_ctx(search_text="2025-01-01~2025-12-31", question="작년에 받은 약은?")).observation
    assert "기록이 없어요" in empty and "(20260725)" not in empty


def test_plain_name_strips_nested_parentheses():
    # 2026-12-17 실측: 심평원 이름 '스테린정(애엽95%에탄올연조엑스(20→1))'의 괄호를 한 겹만 떼서 효능을 못 찾음
    from app.services.chat_tools.records import _core_name, _plain_name

    assert _plain_name("스테린정(애엽95%에탄올연조엑스(20→1))") == "스테린정"
    assert _plain_name("타론캡슐(티로프라미드염산염)") == "타론캡슐"
    assert _core_name("넥시메졸정20mg(에스오메프라졸)") == "넥시메졸정"


def test_loose_records_default_to_last_year_and_all_on_request(monkeypatch):
    """(실험 모드, 2026-12-18) 날짜를 말하지 않으면 최근 3번이 아니라 최근 1년, AI가 '전체'로 적으면 기록 전체.
    최근 1년에 기록이 없으면 그 전 기록을 보여 준다 (사용자 결정: '내가 먹었던 감기약' 같은 질문이 최근 3번 밖을 놓침)."""
    from dataclasses import replace

    from app.services.chat_tools import base as switch
    from app.services.chat_tools import get_my_records

    monkeypatch.setattr(switch, "LOOSE_RULES", True)
    today = datetime.now()
    recent = (today.replace(day=1)).strftime("%Y%m%d")
    meds = InMemoryMedicationsRepository([
        _med(1, "1", recent, name="감기정"),
        _med(2, "1", "20200105", name="옛감기정"),
    ])
    ctx = replace(_ctx(question="내가 먹었던 감기약 뭐 있었어?"), my_meds=meds)

    year = get_my_records(ctx).observation
    assert "감기정" in year and "옛감기정" not in year
    everything = get_my_records(replace(ctx, search_text="전체")).observation
    assert "감기정" in everything and "옛감기정" in everything

    old_only = replace(ctx, my_meds=InMemoryMedicationsRepository([_med(2, "1", "20200105", name="옛감기정")]),
                       care_visits=InMemoryCareVisitsRepository([]))
    assert "옛감기정" in get_my_records(old_only).observation
