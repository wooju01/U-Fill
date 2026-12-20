import json
import pytest

from tests.conftest import assert_error, assert_ok


def test_chat_answers_with_sources(client):
    messages = [{"role": "user", "content": "와파린 먹을 때 조심할 거 있어?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert not body["emergency"]
    assert body["reply"].startswith("[mock 답변]")
    assert body["sources"][0]["product_name"] == "항응고정 (예시)"


def test_chat_keeps_history(client):
    messages = [
        {"role": "user", "content": "와파린이 뭐야?"},
        {"role": "assistant", "content": "항응고제입니다."},
        {"role": "user", "content": "와파린이랑 같이 먹으면 안 되는 거 있어?"},
    ]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert "지난 대화 참고" in body["reply"]


from app.providers.web_search.base import WebSearchProvider  # noqa: E402


class _EmptyWeb(WebSearchProvider):
    def search(self, query, max_results):
        return []


def test_chat_without_any_sources_falls_back_to_general(client):
    # 우리 데이터도, 웹 검색도 0건이면 모델이 일반 원칙으로 답한다 (근거 없음 표시 포함)
    from app.dependencies import web_search_dep
    from app.main import app
    from app.rules.chat_guard import GENERAL_HEALTH_NOTE

    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    messages = [{"role": "user", "content": "가나다라마약 뭐야?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["sources"] == [] and body["web_sources"] == [] and GENERAL_HEALTH_NOTE in body["reply"]
    # AI(mock)가 계획을 못 내면 규칙이 우리 데이터 → 식약처 → 백과사전 순서로 찾는다. 0건이어도 사용한 도구에 보인다
    assert body["tools_used"] == ["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]


def test_chat_empty_results_streams_reply_as_deltas(client):
    # 도구를 돌고도 빈손이면 답이 done에만 있지 않고 delta로도 나온다.
    # 화면은 blocks가 있으면 blocks만 그려서 delta 없는 답은 빈 말풍선이 된다 (실측: 약국·대중교통 질문).
    import json

    from app.dependencies import web_search_dep
    from app.main import app

    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    messages = [{"role": "user", "content": "주변 약국 찾아줄래?"}]
    with client.stream("POST", "/api/v1/chat/stream", json={"messages": messages}) as r:
        assert r.status_code == 200
        events = [json.loads(line) for line in r.iter_lines() if line]
    done = [e for e in events if e["type"] == "done"]
    assert len(done) == 1
    reply = done[0]["response"]["reply"]
    from app.rules.chat_guard import GENERAL_HEALTH_NOTE

    assert reply and GENERAL_HEALTH_NOTE in reply
    assert "".join(e.get("text", "") for e in events if e["type"] == "delta") == reply
    assert any(b["kind"] == "answer" for b in done[0]["response"].get("blocks", []))


def test_chat_symptom_miss_skips_drug_chain(client):
    # 증상 도구가 빈손이면 약 검색 사슬을 돌지 않고 일반 건강 정보로 답한다
    # (실측: '딸꾹질이 안 멈춰'에 증상 1번+약 검색 3번을 돌고 '찾지 못했어요'로 끝남)
    from app.dependencies import llm_dep, web_search_dep
    from app.main import app
    from app.providers.llm.mock import MockLLM

    class SymptomFirstLLM(MockLLM):
        def __init__(self):
            self.calls = 0

        def chat_json(self, system, turns, schema, max_tokens=None):
            props = schema.get("properties", {})
            if "verdict" in props:
                return {"thought": "증상", "verdict": "drugs"}
            if "action" in props:
                self.calls += 1
                if self.calls == 1:
                    return {"thought": "증상으로 찾기", "action": "find_drugs_by_symptom", "query": "딸꾹질"}
                return {"thought": "답", "action": "answer", "query": ""}
            return {}

    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    app.dependency_overrides[llm_dep] = lambda: SymptomFirstLLM()
    messages = [{"role": "user", "content": "딸꾹질이 안 멈춰"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["tools_used"] == ["증상으로 약 찾기"]
    assert "일반 건강 정보" in body["reply"]


def test_chat_off_topic_symptom_match_answers_off_topic(client):
    # 약·건강과 관련 없으면 판단 모델이 안내하고 찾지 않는다
    # (실측: '병점역에서 서울역까지 어깨가?'의 '어깨'에 끌려 어깨 약을 소개함)
    from app.rules.symptoms import OFF_TOPIC_REPLY

    _use_llm(_JudgeLLM(verdict="refuse"))
    messages = [{"role": "user", "content": "흠, 나 집가고싶은데 병점역에서 서울역까지 어깨가?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["reply"] == OFF_TOPIC_REPLY + " 길 찾기(역·버스)는 지하철·지도 앱에서 바로 확인하실 수 있어요."
    assert body["tools_used"] == []


def _label_hit(action, ctx):
    # mock 설명서 조회가 추천과립을 찾은 것처럼 꾸민다 (실서버 실측 재현용)
    from app.schemas.chat import LabelSource
    from app.services.chat_tools.base import ToolResult

    if action == "lookup_drug_label":
        return ToolResult(
            "관찰",
            label_sources=[
                LabelSource(
                    product_name="추천과립",
                    section_type="효능",
                    source="식약처 e약은요",
                    url="https://example.com",
                )
            ],
        )
    return ToolResult("")


def test_chat_judge_true_answers_with_evidence(client, monkeypatch):
    # 판단 모델이 약 질문으로 보면 찾은 자료로 답한다 (관련 없음으로 자르지 않음)
    monkeypatch.setattr("app.services.chat.flow.run_tool", _label_hit)
    _use_llm(_JudgeLLM(verdict="drugs"))
    messages = [{"role": "user", "content": "흠....요즘 뜨는 애니 추천좀"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert "약과 건강 쪽이 아니라서" not in body["reply"]


def test_chat_judge_general_answers_briefly(client, monkeypatch):
    # 판단 모델이 일반으로 보면 짧게 답하고 약으로 연결한다 (철벽 대신)
    monkeypatch.setattr("app.services.chat.flow.run_tool", _label_hit)
    _use_llm(_JudgeLLM(verdict="general", chat_text="요즘은 이세계물이 인기예요. 약이 궁금하시면 '○○ 효능 알려줘'처럼 물어봐 주세요."))
    messages = [{"role": "user", "content": "흠....요즘 뜨는 애니 추천좀"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["tools_used"] == [] and body["steps"] == []
    assert "약과 건강 쪽이 아니라서" not in body["reply"]
    assert "이세계물" in body["reply"] and "효능 알려줘" in body["reply"]


def test_chat_judge_followup_uses_history(client, monkeypatch):
    # '그럼 …' 이어묻기는 앞 대화를 보고 판단한다 — 애니 대화 뒤 애니 추천은 도구 없이 답한다
    _use_llm(_JudgeLLM(verdict="general", chat_text="요즘은 이세계물이 인기예요. 약이 궁금하시면 '○○ 효능 알려줘'처럼 물어봐 주세요."))
    messages = [
        {"role": "user", "content": "요즘 애니 추천좀"},
        {"role": "assistant", "content": "어떤 장르를 좋아하세요?"},
        {"role": "user", "content": "그럼 요즘 애니 추천좀"},
    ]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["tools_used"] == []
    assert "이세계물" in body["reply"]


def test_chat_water_principle_in_answer_prompt():
    # 물을 못 구해 다른 음료와 먹겠단 질문이면 AI가 물 원칙으로 답한다 (규칙 덧붙임 없음)
    from app.prompts.common import COMMON

    assert "enough water" in COMMON["answer_head"]


def test_chat_judge_refuse_skips_tools(client, monkeypatch):
    # 판단 모델이 거절이면 도구를 돌기 전에 안내한다 (일상 대화 먼저 가르기)
    monkeypatch.setattr("app.services.chat.flow.run_tool", _label_hit)
    _use_llm(_JudgeLLM(verdict="refuse"))
    messages = [{"role": "user", "content": "이번 대통령 선거 누구 뽑아야 돼?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["tools_used"] == []
    assert body["reply"].startswith("이 질문은 약·건강 쪽이 아니라서")


def test_chat_general_answer_streams_once(client, monkeypatch):
    # 일반 답변의 delta 결합은 최종 답과 같다 (두 번 말하기 금지 — 실측: 같은 문장 두 번)
    import json

    monkeypatch.setattr("app.services.chat.flow.run_tool", _label_hit)
    _use_llm(_JudgeLLM(verdict="general", chat_text="요즘은 이세계물이 인기예요. 약이 궁금하시면 물어봐 주세요."))
    messages = [{"role": "user", "content": "흠....요즘 뜨는 애니 추천좀"}]
    with client.stream("POST", "/api/v1/chat/stream", json={"messages": messages}) as r:
        assert r.status_code == 200
        events = [json.loads(line) for line in r.iter_lines() if line]
    done = [e for e in events if e["type"] == "done"]
    assert len(done) == 1
    reply = done[0]["response"]["reply"]
    assert reply
    assert "".join(e.get("text", "") for e in events if e["type"] == "delta") == reply


def test_long_drug_match_needs_four_chars():
    # 4글자 이상 낱말이 제품명 앞에 그대로 있을 때만 약 질문으로 본다 (단어 목록 없음)
    from app.services.chat_tools.our_drugs import long_drug_match

    assert long_drug_match("듀피젠트", ["듀피젠트프리필드주"])
    assert long_drug_match("추천과립 뭐야?", ["추천과립(갈근탕가천궁신이엑스)"])
    assert not long_drug_match("요즘 애니 추천좀", ["추천과립(갈근탕가천궁신이엑스)", "애니본정"])
    assert not long_drug_match("판콜", ["판콜에이내복액"])


def test_off_topic_extra_only_for_transit():
    # 길 찾기가 아니면 다음 행동을 덧붙이지 않는다
    from app.rules.symptoms import OFF_TOPIC_REPLY, off_topic_extra

    assert off_topic_extra("이번 대통령 선거 누구 뽑아야 돼?") == ""
    assert off_topic_extra("파이썬 코드 짜줘") == ""
    assert "지하철·지도 앱" in off_topic_extra("병점역에서 서울역까지 어떻게 가?")
    assert OFF_TOPIC_REPLY.startswith("이 질문은 약·건강 쪽이 아니라서")


def test_symptom_terms_covers_stiffness():
    # '결림·뻐근함'도 증상 낱말로 본다 ('어깨 결려'가 관련 없음으로 빠지지 않게)
    from app.rules.symptoms import symptom_terms

    assert symptom_terms("어깨가 결려") == ["결림"]


def test_chat_falls_back_to_web(client):
    # 우리 데이터에 없는 약은 웹 검색 결과로 답하고, 확인되지 않은 정보라고 알린다
    messages = [{"role": "user", "content": "타이레놀이 뭐야?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["sources"] == [] and body["web_sources"][0]["url"].startswith("https://")
    assert body["tools_used"] == ["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]
    assert body["reply"].startswith("[mock 답변]")
    # 안내 문구는 답변 글이 아니라 화면이 web_sources를 보고 표시한다 (대화 기록에 섞여 중복되지 않도록)
    assert "확인되지 않은" not in body["reply"]


def test_chat_web_answer_blocks_ungrounded_numbers(client):
    # 백과사전 근거에 없는 숫자(지어낸 용량)는 막는다
    from app.dependencies import llm_dep
    from app.main import app
    from app.providers.llm.mock import MockLLM

    class InventingLLM(MockLLM):
        def chat(self, system, turns):
            return "성인은 한 번에 1알 드세요."

    app.dependency_overrides[llm_dep] = lambda: InventingLLM()
    messages = [{"role": "user", "content": "타이레놀 몇 알 먹어?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert "보여 드리지 않아요" in body["reply"] and body["web_sources"]


def test_chat_emergency_skips_ai(client):
    # 응급도 모델이 판단한다 — 규칙 선별 없이 판단 verdict로 응급 안내한다
    _use_llm(_JudgeLLM(verdict="emergency"))
    messages = [{"role": "user", "content": "약을 한꺼번에 많이 먹었어요"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["emergency"] and "119" in body["reply"] and body["sources"] == []


def test_chat_last_message_must_be_user(client):
    messages = [{"role": "assistant", "content": "안녕하세요"}]
    assert_error(client.post("/api/v1/chat", json={"messages": messages}), 422, "VALIDATION_ERROR")


def test_chat_follow_up_uses_previous_question(client):
    # 이번 질문에 약 이름이 없어도 앞 질문의 약 이름으로 찾는다 (술 질문 → 식약처 설명서)
    from app.providers.llm.mock import MockLLM

    class _LabelLLM(MockLLM):
        def chat_json(self, system, turns, schema, max_tokens=None):
            props = schema.get("properties", {})
            if "verdict" in props:
                return {"thought": "약", "verdict": "drugs"}
            if "action" in props:
                return {"thought": "라벨", "action": "lookup_drug_label", "query": "와파린 술"}
            return {}

    _use_llm(_LabelLLM())
    messages = [
        {"role": "user", "content": "와파린 먹을 때 조심할 거 있어?"},
        {"role": "assistant", "content": "출혈에 주의하세요."},
        {"role": "user", "content": "그럼 술은 마셔도 돼?"},
    ]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    # 술 질문은 식약처 설명서(주의사항·상호작용)부터 찾는다 (음식 주의 도구는 뺐음). 앞 질문의 약 이름(와파린)으로 찾는다
    assert body["tools_used"][0] == "식약처 약 설명서"
    assert all("와파린" in s["query"] for s in body["steps"]) and "지난 대화 참고" in body["reply"]


def test_chat_blocks_ungrounded_numbers(client):
    # AI가 근거에 없는 숫자(용량·횟수)를 만들면 답변을 막는다
    from app.dependencies import llm_dep
    from app.main import app
    from app.providers.llm.mock import MockLLM

    class InventingLLM(MockLLM):
        def chat(self, system, turns):
            return "하루 3번, 한 번에 2알 드세요."

    app.dependency_overrides[llm_dep] = lambda: InventingLLM()
    messages = [{"role": "user", "content": "해열진통정 하루에 몇 알 먹어?"}]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert "보여 드리지 않아요" in body["reply"] and body["sources"]


from app.providers.llm.base import LLMProvider  # noqa: E402


class _PlanningLLM(LLMProvider):
    """단계마다 정해 둔 행동을 차례로 내고, 계획·답변 프롬프트를 기록하는 가짜 LLM. 목록이 끝나면 answer."""

    def __init__(self, *actions):
        self.actions, self.plans, self.systems = list(actions), [], []

    def chat_json(self, system, turns, schema, max_tokens=None):
        # 계획(행동 고르기)만 기록한다. 항목별 정리 칸 채우기 등 다른 JSON 요청은 빈 칸으로 답한다
        # (예전에는 이것도 계획으로 세고 정해 둔 행동을 하나 써 버렸다)
        if "action" not in schema.get("properties", {}):
            return {}
        self.plans.append(system)
        action = self.actions.pop(0) if self.actions else "answer"
        if isinstance(action, tuple):
            action, query = action
        else:
            query = ""
        return {"thought": f"{action}을(를) 해 본다", "action": action, "query": query}

    def chat(self, system, turns):
        self.systems.append(system)
        return "확인해 드릴게요."


def _use_llm(llm):
    from app.dependencies import llm_dep
    from app.main import app

    app.dependency_overrides[llm_dep] = lambda: llm


class _JudgeLLM(_PlanningLLM):
    """판단(verdict)은 정해 둔 대로, 계획은 그대로 따르는 가짜 LLM."""

    def __init__(self, *actions, verdict, route=None, chat_text=None):
        super().__init__(*actions)
        self.verdict = verdict
        self.route = route
        self.chat_text = chat_text

    def chat_json(self, system, turns, schema, max_tokens=None):
        if "verdict" in schema.get("properties", {}):
            out = {"thought": "판단", "verdict": self.verdict}
            if self.route is not None:
                out["route"] = self.route
            return out
        return super().chat_json(system, turns, schema, max_tokens)

    def chat(self, system, turns):
        if self.chat_text is not None:
            self.systems.append(system)
            return self.chat_text
        return super().chat(system, turns)


def _ask(client, text, headers=None):
    return assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": text}]}, headers=headers))


@pytest.fixture(autouse=True)
def _login(client, auth_headers):
    """모든 API가 로그인 필수라 (main.py) 채팅 테스트는 로그인한 상태로 부른다."""
    client.headers.update(auth_headers)


@pytest.fixture
def my_meds(client, auth_headers):
    """로그인한 사용자의 내 약 2개 (예전 demo 프로필과 같음: 해열진통정·항응고정). 돌려주는 값은 로그인 헤더."""
    from app.dependencies import medications_repo_dep
    from app.main import app
    from app.repositories.medications import InMemoryMedicationsRepository

    repo = InMemoryMedicationsRepository()
    app.dependency_overrides[medications_repo_dep] = lambda: repo
    for drug_id, slots, memo in ((1, ["아침", "저녁"], "식후 복용"), (3, ["아침"], None)):
        res = client.post("/api/v1/medications", json={"drug_id": drug_id, "time_slots": slots, "memo": memo}, headers=auth_headers)
        assert res.status_code == 201, res.text
    yield auth_headers
    app.dependency_overrides.pop(medications_repo_dep, None)


def test_agent_checks_interactions_with_rules(client, my_meds):
    # 내 약(해열진통정·항응고정) + 질문의 약(소염진통정=아스피린) → 규칙이 와파린+아스피린 병용금기를 찾는다
    llm = _PlanningLLM("check_interactions")
    _use_llm(llm)
    body = _ask(client, "소염진통정이랑 내 약 같이 먹어도 돼?", my_meds)
    assert body["tools_used"] == ["같이 먹어도 되는지 확인"]
    assert "병용금기" in llm.systems[-1] and "와파린" in llm.systems[-1]


def test_records_conversation_inputs_have_no_alcohol_without_alcohol_question(client, my_meds):
    """술 얘기가 전혀 없는 3턴 대화에서 모델에 들어간 입력(판단·계획·답변의 시스템·대화·근거)에
    술·알코올·음주가 하나도 없음을 검증한다 (실측: '리스트업 해서 자세하게'에 술 문장이 붙음).
    조립이 깨끗하면 남은 원인은 모델 생성물이다.
    """

    class _RecordingLLM(_JudgeLLM):
        def __init__(self, *actions):
            super().__init__(*actions, verdict="drugs", chat_text="확인했어요.")
            self.inputs: list[str] = []

        def chat_json(self, system, turns, schema, max_tokens=None):
            self.inputs.append(system)
            self.inputs.extend(t.content for t in turns)
            return super().chat_json(system, turns, schema, max_tokens)

        def chat(self, system, turns):
            self.inputs.append(system)
            self.inputs.extend(t.content for t in turns)
            return super().chat(system, turns)

    llm = _RecordingLLM("get_my_records", "answer", "get_my_records")
    _use_llm(llm)
    history = []
    for text in ("내가 먹었던 약 알려줘", "더 정확히 알려줄래?", "아니아니, 이 약들 리스트업 해서 더 자세하게 알려줘"):
        body = assert_ok(
            client.post(
                "/api/v1/chat",
                json={"messages": history + [{"role": "user", "content": text}]},
            )
        )
        history += [{"role": "user", "content": text}, {"role": "assistant", "content": body["reply"]}]
    blob = "\n".join(llm.inputs + [h["content"] for h in history])
    assert not any(w in blob for w in ("술", "알코올", "알콜", "음주", "맥주", "소주")), blob[-500:]
    assert "술" not in history[-1]["content"]


def test_agent_reads_my_meds(client, my_meds):
    llm = _PlanningLLM("get_my_records")
    _use_llm(llm)
    body = _ask(client, "내가 뭐 먹고 있지?", my_meds)
    # 약 이름은 답 아래 목록으로 규칙이 붙이므로 AI에게는 가린다 (이름을 옮겨 적은 문장이 모두 빠져 요약이 사라졌음)
    assert body["tools_used"] == ["내 약·내 기록"] and "항응고정" not in llm.systems[-1]
    assert "항응고정" in body["reply"]


def test_agent_skips_encyclopedia_for_my_records(client, my_meds):
    """내 정보 질문은 AI가 백과사전을 골라도 찾지 않고 내 정보에서 가져온 것만으로 답한다."""
    llm = _PlanningLLM("get_my_records", ("search_encyclopedia", "항응고정"))
    _use_llm(llm)
    body = _ask(client, "지금 먹는 약은 뭐야?", my_meds)
    assert body["tools_used"] == ["내 약·내 기록"]
    assert body["web_sources"] == []


def test_agent_record_question_skips_filler_name_search(client, my_meds):
    """내 정보 질문은 AI가 내 정보 도구를 고르면 그대로 찾는다 (규칙이 고쳐 주지 않는다)."""
    llm = _JudgeLLM(("get_my_records", "지금 먹는 약"), verdict="drugs")
    _use_llm(llm)
    body = _ask(client, "지금 먹는 약은 뭐야?", my_meds)
    assert body["tools_used"] == ["내 약·내 기록"]


def test_record_follow_up_keeps_record_hints(client, my_meds):
    """'무슨약이있어?'처럼 약 이름 없이 이어 물어도 AI가 내 정보 도구를 고르면 그대로 찾는다."""
    llm = _JudgeLLM(("get_my_records", "무슨약"), verdict="drugs")
    _use_llm(llm)
    messages = [
        {"role": "user", "content": "지금 먹는 약은 뭐야?"},
        {"role": "assistant", "content": "지금 먹는 약은 해열진통정이에요."},
        {"role": "user", "content": "무슨약이있어?"},
    ]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}, headers=my_meds))
    assert body["tools_used"] == ["내 약·내 기록"]
    assert body["web_sources"] == []


def test_agent_symptom_tool_used_as_picked(client):
    """AI가 고른 증상 도구는 그대로 쓴다 (규칙이 약 이름 검색으로 돌리지 않는다)."""
    llm = _PlanningLLM(("find_drugs_by_symptom", "두통"))
    _use_llm(llm)
    body = _ask(client, "머리 아픈데 약 뭐 있어?")
    assert body["tools_used"][0] == "증상으로 약 찾기"


def test_agent_answers_after_records_without_name_search(client, my_meds):
    """내 기록을 찾았고 효능·부작용을 묻지 않았으면 약 이름으로 더 찾지 않고 답한다."""
    llm = _PlanningLLM("get_my_records", ("search_our_drugs", "항응고정"))
    _use_llm(llm)
    body = _ask(client, "4월 8일에 받은약은 뭐가있어?", my_meds)
    assert body["tools_used"] == ["내 약·내 기록"]


def test_chat_needs_login(client):
    # 다른 API와 같이 채팅도 로그인이 필요하다 (토큰이 틀리면 401)
    res = client.post(
        "/api/v1/chat", json={"messages": [{"role": "user", "content": "타이레놀 뭐야?"}]}, headers={"Authorization": "Bearer x"}
    )
    assert_error(res, 401, "INVALID_TOKEN")


def test_my_meds_empty_when_none_registered(client):
    # 로그인했지만 등록한 약이 없으면 없다고 넘긴다 (예전 demo 프로필의 약이 섞이지 않는다)
    llm = _PlanningLLM("get_my_records")
    _use_llm(llm)
    _ask(client, "내가 뭐 먹고 있지?")
    assert "등록된 약이 없습니다" in llm.systems[-1] and "항응고정" not in llm.systems[-1]


def test_empty_records_answered_by_model_without_search(client):
    # 기록이 비면 NO_SOURCE 고정문 대신 모델이 빈 기록 안내를 쓴다 (약 DB를 더 찾지 않는다)
    llm = _PlanningLLM(("get_my_records", "내가 먹은 약"))
    _use_llm(llm)
    body = _ask(client, "내가 먹은 약 알려줘")
    assert body["tools_used"] == ["내 약·내 기록"]
    assert body["reply"] == "확인해 드릴게요."
    assert "약 이름이나 성분 이름" not in body["reply"]


def test_agent_small_talk_uses_no_tool(client):
    # 잡담은 판단 모델이 가름한다 — 입구에서 general이면 도구를 돌리기 전에 답한다
    llm = _JudgeLLM(verdict="general", chat_text="확인해 드릴게요.")
    _use_llm(llm)
    body = _ask(client, "안녕!")
    assert body["tools_used"] == [] and llm.plans == []
    assert body["reply"] == "확인해 드릴게요."


def test_agent_chitchat_without_drug_skips_tools(client):
    # '오늘 너 뭐했어?'처럼 약 이야기가 아니면 판단 verdict로 일반 답변한다 (계획·도구 없음)
    llm = _JudgeLLM(verdict="general", chat_text="확인해 드릴게요.")
    _use_llm(llm)
    body = _ask(client, "오늘 너 뭐했어?")
    assert body["tools_used"] == [] and body["steps"] == [] and llm.plans == []
    assert body["reply"] == "확인해 드릴게요."


def test_agent_typo_drug_still_searches(client):
    # 오타 약 이름('타이네놀 뭐야?')은 잡담으로 보지 않고 검색으로 간다 (교정 흐름이 살음)
    llm = _PlanningLLM(("search_our_drugs", "타이네놀"))
    _use_llm(llm)
    body = _ask(client, "타이네놀 뭐야?")
    assert body["tools_used"][0] == "우리 약 정보 검색"  # 못 찾으면 다음 도구로 이어진다 (교정 흐름)


def test_agent_game_chitchat_skips_tools(client):
    # '끝말잇기 ㄱ?'처럼 놀이는 판단 verdict로 일반 답변한다 (계획·도구 없음)
    llm = _JudgeLLM(verdict="general", chat_text="확인해 드릴게요.")
    _use_llm(llm)
    body = _ask(client, "끝말잇기 ㄱ?")
    assert body["tools_used"] == [] and body["steps"] == [] and llm.plans == []
    assert body["reply"] == "확인해 드릴게요."


def test_agent_followup_chitchat_ignores_history_drug(client):
    # 약 대화 뒤의 잡담('흠, 심심한데')은 판단 verdict로 일반 답변한다 (앞 약을 끌어와 찾지 않음)
    llm = _JudgeLLM(verdict="general", chat_text="확인해 드릴게요.")
    _use_llm(llm)
    body = assert_ok(client.post("/api/v1/chat", json={"messages": [
        {"role": "user", "content": "엑손SR정 뭐야?"},
        {"role": "assistant", "content": "엑손SR정은 근육 연축을 완화해요."},
        {"role": "user", "content": "흠, 심심한데"},
    ]}))
    assert body["tools_used"] == [] and body["steps"] == [] and llm.plans == []
    assert body["reply"] == "확인해 드릴게요."


def test_agent_gets_keyword_hint_but_decides_itself(client):
    # 키워드 힌트는 없다 — AI가 고른 도구를 그대로 따른다
    llm = _PlanningLLM("search_encyclopedia")
    _use_llm(llm)
    body = _ask(client, "항응고정이랑 같이 먹으면 안 되는 음식 있어?")
    assert "[Hint]" not in llm.plans[0]
    assert body["tools_used"] == ["백과사전 검색"]


def test_agent_broken_format_then_answers_without_search(client):
    # AI 형식이 틀리면 고쳐 묻고, 그래도 틀리면 모델 답이 선다 (첫 단계라 빈손 분기를 건너뛰고 답 단계로)
    llm = _PlanningLLM("없는_도구")
    _use_llm(llm)
    body = _ask(client, "항응고정 먹고 술 마셔도 돼?")
    from app.rules.chat_guard import GENERAL_HEALTH_NOTE

    assert body["tools_used"] == [] and body["reply"] == "확인해 드릴게요.\n\n" + GENERAL_HEALTH_NOTE


def test_agent_invalid_plan_answers_without_search(client):
    # 형식이 틀린 계획은 고쳐 묻고, 그래도 틀리면 모델 답이 선다 (첫 단계라 빈손 분기를 건너뛰고 답 단계로)
    llm = _PlanningLLM("없는_도구")
    _use_llm(llm)
    body = _ask(client, "와파린 알려줘")
    from app.rules.chat_guard import GENERAL_HEALTH_NOTE

    assert body["tools_used"] == [] and body["reply"] == "확인해 드릴게요.\n\n" + GENERAL_HEALTH_NOTE


def test_agent_runs_several_tools_and_sees_previous_results(client):
    # AI가 여러 도구를 차례로 부르고, 다음 계획 때 앞 결과를 본다
    llm = _PlanningLLM(("search_our_drugs", "와파린"), ("search_encyclopedia", "와파린"))
    _use_llm(llm)
    body = _ask(client, "와파린 알려주고 부작용도 알려줘")
    assert body["tools_used"] == ["우리 약 정보 검색", "백과사전 검색"]
    assert "항응고정 (예시)" in llm.plans[1]  # 두 번째 계획에 첫 도구 결과가 들어 있다
    assert [s["query"] for s in body["steps"]] == ["와파린", "와파린"]
    assert "[우리 약 정보 검색]" in llm.systems[-1] and "[백과사전 검색]" in llm.systems[-1]


def test_agent_answer_after_search_stands(client):
    # 결과를 찾았으면 모델이 답하기로 한 게 선다 (규칙이 다음 자료로 잇지 않는다)
    llm = _PlanningLLM(("search_our_drugs", "와파린"), "answer")
    _use_llm(llm)
    body = _ask(client, "와파린 부작용 알려줘")
    assert body["tools_used"] == ["우리 약 정보 검색"] and not any(s["by_rule"] for s in body["steps"])
    assert body["reply"] == "확인해 드릴게요."


def test_agent_repeating_same_search_is_redirected(client):
    llm = _PlanningLLM(("search_our_drugs", "타이레놀"), ("search_our_drugs", "타이레놀"))
    _use_llm(llm)
    body = _ask(client, "타이레놀 부작용 알려줘")
    assert body["tools_used"][:2] == ["우리 약 정보 검색", "식약처 약 설명서"]


def test_agent_stops_after_max_steps(client):
    from app.services.chat import MAX_STEPS

    # 검색어가 다른 검색은 반복으로 보지 않는다 (병용·내 약·음식 도구는 한 번만 — 아래 테스트)
    llm = _PlanningLLM(*[("search_our_drugs", f"해열진통정{i}") for i in range(10)])
    _use_llm(llm)
    body = _ask(client, "해열진통정 계속 찾아줘")
    assert len(body["tools_used"]) == MAX_STEPS and len(llm.systems) == 1


def test_agent_adds_safety_note_to_overconfident_reply(client, my_meds):
    class SureLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "같이 드셔도 괜찮습니다."

    _use_llm(SureLLM("check_interactions"))
    body = _ask(client, "소염진통정이랑 내 약 같이 먹어도 돼?", my_meds)
    assert "안전하다는 뜻은 아니에요" in body["reply"] and "괜찮습니다" not in body["reply"]


def test_no_food_tool_in_agent():
    # 음식 주의 데이터는 넣지 않기로 함(팀 결정) — 늘 '결과 없음'인 도구로 한 단계를 쓰지 않게 뺐다.
    # 음식·술 질문은 계획 프롬프트가 식약처 설명서로 이끈다
    from app.prompts.common import COMMON
    from app.services.chat_tools import TOOLS

    assert "get_food_cautions" not in TOOLS
    assert "lookup_drug_label" in COMMON["plan"]


class _NumberWeb(WebSearchProvider):
    """숫자가 들어 있는 백과사전 결과를 돌려주는 가짜 검색."""

    def search(self, query, max_results):
        from app.providers.web_search.base import WebResult

        return [WebResult("판콜에이내복액 - 네이버 지식백과", "https://terms.naver.com/x", "1병 (30mL) 중 아세트아미노펜 300.0mg")]


def test_chat_web_answer_allows_numbers_in_source(client):
    # 백과사전 근거에 실제로 있는 숫자(성분량)는 허용한다
    from app.dependencies import web_search_dep
    from app.main import app

    class QuotingLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "판콜에이내복액 1병에는 아세트아미노펜 300.0mg이 들어 있어요."

    app.dependency_overrides[web_search_dep] = lambda: _NumberWeb()
    _use_llm(QuotingLLM("search_encyclopedia"))
    body = _ask(client, "판콜에이가 뭐야?")
    assert "300.0mg" in body["reply"] and body["web_sources"]


def test_chat_web_answer_blocks_number_not_in_source(client):
    # 근거에 성분량이 있어도, 근거에 없는 복용 횟수를 지어내면 막는다
    from app.dependencies import web_search_dep
    from app.main import app

    class DosingLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "아세트아미노펜 300.0mg이 들어 있으니 하루 3번 드세요."

    app.dependency_overrides[web_search_dep] = lambda: _NumberWeb()
    _use_llm(DosingLLM("search_encyclopedia"))
    body = _ask(client, "판콜에이가 뭐야?")
    assert "보여 드리지 않아요" in body["reply"]


def test_chat_adds_note_when_ai_says_no_side_effects(client):
    class NoEffectLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "등록된 정보에서는 확인된 부작용이 없습니다."

    _use_llm(NoEffectLLM("search_our_drugs"))
    body = _ask(client, "와파린 부작용 있어?")
    assert "부작용이 없다는 뜻은 아니에요" in body["reply"]


def test_chat_answers_from_drug_label_before_web(client):
    # 우리 데이터에 없으면 백과사전보다 식약처 약 설명서를 먼저 쓴다 (mock: '감기약'에만 예시 결과)
    body = _ask(client, "감기약 부작용 알려줘")
    assert body["tools_used"] == ["우리 약 정보 검색", "식약처 약 설명서"]
    assert body["web_sources"] == [] and body["sources"] == []
    assert [s["section_type"] for s in body["label_sources"]] == ["부작용"]
    assert body["label_sources"][0]["product_name"] == "종합감기정 (예시)"


def test_agent_retries_with_question_when_ai_query_finds_nothing(client):
    # AI가 검색어를 바꿔 적어 못 찾으면 원래 질문으로 다시 찾는다 (항응고정 → 비타민K 채소)
    llm = _PlanningLLM(("search_our_drugs", "항응고제 부작용"))
    _use_llm(llm)
    body = _ask(client, "항응고정 부작용 알려줘")
    assert body["tools_used"][0] == "우리 약 정보 검색" and body["steps"][0]["found"]
    assert body["steps"][0]["query"] == "항응고정 부작용 알려줘"


def test_agent_same_drug_with_extra_words_counts_as_repeat(client):
    # '와파린' 다음 '와파린 주의사항'은 같은 검색으로 보고, 이미 찾았으니 답한다
    llm = _PlanningLLM(("search_our_drugs", "와파린"), ("search_our_drugs", "와파린 주의사항"))
    _use_llm(llm)
    body = _ask(client, "와파린 먹을 때 조심할 거 있어?")
    assert body["tools_used"] == ["우리 약 정보 검색"]


def test_agent_small_talk_judgment_stands(client):
    # AI가 잡담(none)으로 보면 답하기로 본다 (첫 단계라 빈손 분기를 건너뛰고 답 단계로, 강제 검색 없음)
    llm = _PlanningLLM("none")
    _use_llm(llm)
    body = _ask(client, "타이레놀은 하루에 몇개씩먹어야해?")
    from app.rules.chat_guard import GENERAL_HEALTH_NOTE

    assert body["tools_used"] == [] and body["reply"] == "확인해 드릴게요.\n\n" + GENERAL_HEALTH_NOTE


def test_agent_answers_off_topic_question_without_search(client):
    # 판단 모델이 관련 없다고 보면 찾지 않고 정해진 안내로 답한다
    from app.rules.symptoms import OFF_TOPIC_REPLY

    _use_llm(_JudgeLLM(verdict="refuse"))
    body = _ask(client, "이번 대통령 선거 누구 뽑아야 돼?")
    assert body["reply"] == OFF_TOPIC_REPLY and body["tools_used"] == []


def test_agent_off_topic_needs_ai_and_rule_to_agree(client):
    # 약·건강 낱말이 없어도 AI가 도구를 고르면 그대로 찾는다
    llm = _PlanningLLM("search_our_drugs")
    _use_llm(llm)
    assert _ask(client, "이번 대통령 선거 누구 뽑아야 돼?")["tools_used"][0] == "우리 약 정보 검색"
    # 낱말이 우리 약 DB의 제품명이어도 AI가 잡담으로 보면 답하기로 본다 (강제 검색 없음)
    llm = _PlanningLLM("none")
    _use_llm(llm)
    body = _ask(client, "항응고정 알아?")
    from app.rules.chat_guard import GENERAL_HEALTH_NOTE

    assert body["tools_used"] == [] and body["reply"] == "확인해 드릴게요.\n\n" + GENERAL_HEALTH_NOTE


def test_agent_does_not_search_invented_drug_name(client):
    # 질문에 없는 약 이름(프롬프트 예시 '타이레놀')을 AI가 검색어로 적으면 원래 질문으로 찾는다.
    # 관련 없는 질문은 판단 모델이 안내한다
    from app.rules.symptoms import OFF_TOPIC_REPLY

    _use_llm(_JudgeLLM(verdict="refuse"))
    body = _ask(client, "파이썬으로 정렬 코드 짜줘")
    assert body["reply"] == OFF_TOPIC_REPLY and body["tools_used"] == []
    llm = _PlanningLLM(("search_our_drugs", "타이레놀"))
    _use_llm(llm)
    body = _ask(client, "항응고정 먹을 때 조심할 거 있어?")
    assert body["steps"][0]["query"] != "타이레놀" and "항응고정" in body["steps"][0]["query"]
    # 질문의 약 이름을 조금 바꿔 적은 것은 그대로 ('항응고정' → '항응고정 (예시)')
    llm = _PlanningLLM(("search_our_drugs", "항응고정 예시"))
    _use_llm(llm)
    assert _ask(client, "항응고정 먹을 때 조심할 거 있어?")["steps"][0]["query"] == "항응고정 예시"


def test_agent_answers_capability_question_without_search(client):
    # '뭘 할수있다고?'는 판단 verdict로 AI가 기능 소개로 답한다 (계획·도구 호출 없음)
    llm = _JudgeLLM(verdict="capability")
    _use_llm(llm)
    body = _ask(client, "뭘 할수있다고?")
    assert body["reply"] == "확인해 드릴게요." and body["tools_used"] == []
    assert body["steps"] == [] and llm.plans == [] and llm.systems != []


def test_agent_capability_falls_back_to_fixed_reply(client):
    # AI 답이 비면 정해진 안내로 대신 답한다
    from app.providers.llm.mock import MockLLM
    from app.rules.chat_guard import paragraphize
    from app.rules.symptoms import CAPABILITY_REPLY

    class EmptyLLM(MockLLM):
        def chat_json(self, system, turns, schema, max_tokens=None):
            if "verdict" in schema.get("properties", {}):
                return {"thought": "판단", "verdict": "capability"}
            return None

        def chat(self, system, turns):
            return ""

    _use_llm(EmptyLLM())
    body = _ask(client, "뭘 할수있다고?")
    assert body["reply"] == paragraphize(CAPABILITY_REPLY) and body["tools_used"] == []
    assert body["steps"] == []


def test_agent_capability_with_drug_name_still_searches(client):
    # 약 이름이 있으면 약 질문으로 본다 ('도와줘'가 붙어도 검색한다)
    llm = _PlanningLLM(("search_our_drugs", "항응고정"))
    _use_llm(llm)
    body = _ask(client, "항응고정 부작용 알려줘 도와줘")
    assert body["tools_used"][0] == "우리 약 정보 검색"


def test_agent_corrects_short_typo_below_trigram_gate(client):
    # trigram에 안 걸리는 짧은 오타('항응구정')도 같은 두 글자 제품명에서 교정한다
    from app.dependencies import web_search_dep
    from app.main import app

    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    try:
        _use_llm(_PlanningLLM(
            ("search_our_drugs", "항응구정에 관하여"), ("lookup_drug_label", "항응구정"),
            ("search_encyclopedia", "항응구정"),
        ))
        body = _ask(client, "항응구정에 관하여")
    finally:
        app.dependency_overrides.pop(web_search_dep, None)
    assert body["tools_used"].count("우리 약 정보 검색") == 2
    assert any("오타 교정" in s["thought"] for s in body["steps"])
    assert "항응고정" in body["steps"][-1]["query"]


def test_agent_answers_usage_question_with_guide_and_link(client):
    # '어떻게 등록해?'는 판단 verdict로 AI가 쓰는 법 안내로 답한다 (내 정보 버튼 포함)
    llm = _JudgeLLM(verdict="capability")
    _use_llm(llm)
    body = _ask(client, "어떻게 등록해?")
    assert body["reply"] == "확인해 드릴게요." and body["tools_used"] == []
    assert body["steps"] == [] and llm.plans == []
    assert [link["page"] for link in body["links"]] == ["medications"]


def _stream(client, text, drug_names=None):
    import json

    body = {"messages": [{"role": "user", "content": text}]}
    if drug_names:
        body["drug_names"] = drug_names
    res = client.post("/api/v1/chat/stream", json=body)
    assert res.status_code == 200 and res.headers["content-type"].startswith("application/x-ndjson")
    return [json.loads(line) for line in res.text.splitlines() if line]


def test_chat_stream_reports_progress_then_answer(client):
    from app.schemas.common import DISCLAIMER

    llm = _PlanningLLM(("search_our_drugs", "와파린"))
    _use_llm(llm)
    # 실시간 생각(thought)은 따로 확인한다 (test_plan_thought_streams_word_by_word)
    events = [e for e in _stream(client, "와파린 먹을 때 조심할 거 있어?") if e["type"] != "thought"]
    types = [e["type"] for e in events]
    # 입구 판단 status + 질문 살펴보기 status
    assert types == ["status", "status", "thinking", "tool", "tool_done", "thinking", "answering", "delta", "done"]
    tool, tool_done = events[3], events[4]
    assert tool["step"]["tool"] == "우리 약 정보 검색" and tool["step"]["thought"] and not tool["step"]["found"]
    assert tool_done["step"]["found"]
    done = events[-1]["response"]
    assert done["disclaimer"] == DISCLAIMER and done["reply"] == "확인해 드릴게요." and done["sources"]


def test_chat_stream_emergency_sends_only_done(client):
    _use_llm(_JudgeLLM(verdict="emergency"))
    events = _stream(client, "약을 한꺼번에 많이 먹었어요")
    # 입구 판단 status + done (응급은 답 델타 없이 끝난다)
    assert [e["type"] for e in events] == ["status", "done"] and events[-1]["response"]["emergency"]


def test_chat_stream_error_is_last_line_in_standard_format(client):
    class BrokenLLM(_PlanningLLM):
        def chat_json(self, system, turns, schema, max_tokens=None):
            raise RuntimeError("모델 서버 꺼짐")

    _use_llm(BrokenLLM())
    events = _stream(client, "와파린 알려줘")
    error = events[-1]
    assert error["type"] == "error" and error["error"]["code"] == "INTERNAL_ERROR"
    assert set(error["error"]) == {"code", "message", "status", "request_id", "details"}


def test_chat_stream_validates_request(client):
    res = client.post("/api/v1/chat/stream", json={"messages": [{"role": "assistant", "content": "안녕"}]})
    assert_error(res, 422, "VALIDATION_ERROR")


class _StreamingLLM(_PlanningLLM):
    """답변을 토큰 조각으로 나눠 보내는 가짜 LLM."""

    def __init__(self, pieces, *actions):
        super().__init__(*actions)
        self.pieces = pieces

    def chat_stream(self, system, turns):
        yield from self.pieces


def test_chat_stream_sends_answer_sentence_by_sentence(client):
    pieces = ["항응고정은 출혈", " 위험이 있습니다. 비타민K", "가 많은 채소는 주의하세요.", "\n\n* 상담하세요"]
    _use_llm(_StreamingLLM(pieces, ("search_our_drugs", "와파린")))
    events = _stream(client, "와파린 먹을 때 조심할 거 있어?")
    deltas = [e["text"] for e in events if e["type"] == "delta"]
    # 문장 단위로, 해요체로 바꿔서, 목록 기호는 떼고 보낸다. 사이 글자는 문장 앞에 붙고, 주제가 바뀌면(주의 → 상담) 문단을 띄운다.
    # 끝맺지 않은 목록 항목은 마침표로 닫는다 (다음 문장과 한 문장으로 붙지 않게)
    assert deltas == ["항응고정은 출혈 위험이 있어요.", " 비타민K가 많은 채소는 주의하세요.", "\n\n상담하세요."]
    assert events[-1]["type"] == "done"


def test_chat_stream_stops_before_sentence_with_ungrounded_number(client):
    # 근거에 없는 숫자가 든 문장은 화면에 보내지 않고, 최종 답변은 차단 안내
    pieces = ["항응고정은 출혈 위험이 있어요. ", "출혈은 3일 안에 생길 수 있어요. ", "상담하세요."]
    _use_llm(_StreamingLLM(pieces, ("search_our_drugs", "와파린")))
    events = _stream(client, "와파린 먹을 때 조심할 거 있어?")
    deltas = [e["text"] for e in events if e["type"] == "delta"]
    assert deltas == ["항응고정은 출혈 위험이 있어요."]
    assert "보여 드리지 않아요" in events[-1]["response"]["reply"]


def test_food_words_drop_interaction_hint():
    # 음식 질문은 식약처 설명서로, 병용 질문은 병용 확인으로 — 계획 프롬프트가 가른다
    from app.prompts.common import COMMON

    assert "lookup_drug_label" in COMMON["plan"]
    assert "check_interactions" in COMMON["plan"]


def test_interactions_for_unknown_drug_stops_without_results(client):
    # 질문의 약(판콜)이 우리 데이터에 없으면 내 약끼리 결과로 답하지 않고 빈손으로 끝난다 (모델 답이 선다)
    from app.rules.chat_guard import NO_SOURCE_REPLY

    llm = _PlanningLLM("check_interactions")
    _use_llm(llm)
    body = _ask(client, "판콜이랑 같이 먹으면 안되는 약은?")
    assert body["steps"][0]["tool"] == "같이 먹어도 되는지 확인" and not body["steps"][0]["found"]
    assert body["tools_used"] == ["같이 먹어도 되는지 확인"] and body["reply"] == NO_SOURCE_REPLY


def test_planner_answer_without_results_stands(client):
    # 결과가 없는데 답하기로 하면 모델 답이 선다 (규칙이 다음 자료로 잇지 않는다)
    from app.rules.chat_guard import NO_SOURCE_REPLY

    llm = _PlanningLLM(("search_our_drugs", "판콜"), "answer")
    _use_llm(llm)
    body = _ask(client, "판콜이랑 먹을때 주의해야할 음식있어?")
    assert not any(s["by_rule"] for s in body["steps"])
    assert body["tools_used"] == ["우리 약 정보 검색"] and body["reply"] == NO_SOURCE_REPLY


def test_empty_results_fall_back_to_general_principles(client):
    # 자료가 하나도 없으면 NO_SOURCE 대신 모델이 일반 원칙으로 답한다 (근거 없음 표시 포함)
    from app.rules.chat_guard import GENERAL_HEALTH_NOTE

    llm = _JudgeLLM(
        ("search_our_drugs", "판콜 술"),
        ("lookup_drug_label", "판콜 술"),
        verdict="drugs",
        chat_text="일반 원칙으로 안내해 드릴게요. 정확한 내용은 약사와 상의하세요.",
    )
    _use_llm(llm)
    body = _ask(client, "판콜이랑 술 같이 먹어도 돼?")
    assert not body["sources"]
    assert "일반 원칙으로 안내해 드릴게요" in body["reply"] and GENERAL_HEALTH_NOTE in body["reply"]


def test_ai_query_keeps_drug_names_only_and_thought_has_no_conclusion(client):
    class ConcludingLLM(_PlanningLLM):
        def chat_json(self, system, turns, schema, max_tokens=None):
            if "verdict" in schema.get("properties", {}):
                return {"thought": "약 질문", "verdict": "drugs"}
            if self.plans:
                return {"thought": "", "action": "answer", "query": ""}
            self.plans.append(system)
            return {"thought": "콜라와 타이레놀 상호작용 정보가 없습니다. 따라서 안전하다고 볼 수 있습니다.", "action": "lookup_drug_label", "query": "콜라 타이레놀 상호작용"}

    _use_llm(ConcludingLLM())
    body = _ask(client, "타이레놀 콜라랑 먹어도 돼?")
    step = body["steps"][0]
    assert step["query"] in ("콜라 타이레놀", "타이레놀 콜라랑 먹어도 돼?")
    assert step["thought"] == "'식약처 약 설명서' 도구로 찾아볼게요"


def test_chat_suggests_similar_name_when_nothing_found(client):
    # 아무 자료도 못 찾으면 오타로 보이는 이름의 비슷한 실제 이름을 제안한다 (답하지는 않는다)
    from app.dependencies import web_search_dep
    from app.main import app
    from app.providers.web_search.base import NameSuggestion

    class TypoWeb(_EmptyWeb):
        def suggest(self, query, limit=3):
            return [NameSuggestion("판콜애이", "판콜에이내복액")]

    app.dependency_overrides[web_search_dep] = lambda: TypoWeb()
    llm = _PlanningLLM(("search_our_drugs", "판콜애이"))
    _use_llm(llm)
    body = _ask(client, "판콜애이 부작용 알려줘")
    assert body["suggestions"] == [{"original": "판콜애이", "name": "판콜에이내복액"}]
    assert "혹시" in body["reply"] and llm.systems == []  # AI 답변은 만들지 않는다


def test_dose_advice_sentence_is_dropped_with_note(client):
    class DosingQuoteLLM(_PlanningLLM):
        def chat(self, system, turns):
            return "판콜에이내복액에는 아세트아미노펜 300.0mg이 들어 있어요. 1병씩 드세요. 상담하세요."

    from app.dependencies import web_search_dep
    from app.main import app

    app.dependency_overrides[web_search_dep] = lambda: _NumberWeb()
    _use_llm(DosingQuoteLLM("search_encyclopedia"))
    body = _ask(client, "판콜에이 어떻게 먹어?")
    assert "1병씩 드세요" not in body["reply"] and "300.0mg이 들어 있어요" in body["reply"]
    assert "복용량·횟수는 처방이나" in body["reply"]


def test_rewrite_verdict_summarizes_previous_answer(client):
    # 무엇을 요약할지는 판단 모델이 가름한다 — verdict가 rewrite면 직전 AI 답변을 요약한다
    from app.services.chat import REWRITE_TOOL

    llm = _SummaryLLM({"side_effects": [], "avoid": [], "key_points": []})
    _use_llm(llm)
    body = assert_ok(
        client.post(
            "/api/v1/chat",
            json={
                "messages": [
                    {"role": "user", "content": "프라네어캡슐"},
                    {"role": "assistant", "content": "프라네어캡슐은 기관지천식에 사용돼요."},
                    {"role": "user", "content": "요약해서 알려줘"},
                ]
            },
        )
    )
    assert body["tools_used"] == [REWRITE_TOOL]


class _SummaryLLM(LLMProvider):
    """요약 칸을 정해 둔 값으로 채우는 가짜 LLM."""

    def __init__(self, fields):
        self.fields, self.calls = fields, 0

    def chat(self, system, turns):
        raise AssertionError("요약은 글을 쓰게 하지 않는다")

    def chat_json(self, system, turns, schema, max_tokens=None):
        if "verdict" in schema.get("properties", {}):
            return {"thought": "요약", "verdict": "rewrite"}
        self.calls += 1
        assert "side_effects" in schema["properties"]  # 도구 고르기가 아니라 요약 칸
        return self.fields


_PREVIOUS = (
    "프라네어캡슐은 기관지천식, 알레르기비염에 사용돼요.\n\n"
    "쇼크, 백혈구감소, 혈소판감소, 간기능장애 등의 부작용이 나타날 수 있어요.\n\n"
    "유당 불내성 분은 이 약을 복용하면 안 돼요."
)


def _summary(client, llm):
    _use_llm(llm)
    messages = [
        {"role": "user", "content": "프라네어캡슐"},
        {"role": "assistant", "content": _PREVIOUS},
        {"role": "user", "content": "요약해서 알려줘"},
    ]
    return assert_ok(client.post("/api/v1/chat", json={"messages": messages}))


def test_chat_summary_request_uses_ai_picked_items(client):
    llm = _SummaryLLM(
        {
            # '두통'은 앞 답변에 없으므로 버린다
            "side_effects": ["쇼크", "두통", "간기능장애"],
            # '쇼크'는 부작용 문장에만 있으므로 조심할 사람으로 쓰지 않는다
            "avoid": ["유당 불내성", "쇼크"],
        }
    )
    body = _summary(client, llm)
    assert llm.calls == 1  # 도구는 고르지 않고 요약 칸만 한 번
    assert body["tools_used"] == ["앞 답변 요약"] and body["sources"] == []
    # 주제마다 문단을 나눈다
    assert body["reply"] == (
        "프라네어캡슐은 기관지천식, 알레르기비염에 사용돼요.\n\n대표적인 부작용은 쇼크, 간기능장애 등이에요.\n\n"
        "유당 불내성에 해당하는 분은 먹기 전에 꼭 의사나 약사와 상의하세요."
    )


def test_chat_summary_falls_back_to_rule_when_ai_invents(client):
    # 앞 답변에 없는 내용뿐이면 규칙이 앞 답변을 줄인다
    body = _summary(client, _SummaryLLM({"side_effects": ["졸음"], "avoid": []}))
    assert body["reply"].startswith("프라네어캡슐은 기관지천식, 알레르기비염에 사용돼요.\n\n쇼크, 백혈구감소, 혈소판감소 등의")


def test_thought_without_search_intent_is_replaced():
    from app.services.chat import _clean_thought

    # 찾는다는 말 없이 사실을 단정한 생각은 화면에 보이지 않게 바꾼다
    assert _clean_thought("프라네어캡슐은 탁센의 한 종류예요.", "lookup_drug_label") == "'식약처 약 설명서' 도구로 찾아볼게요"
    assert _clean_thought("프라네어캡슐 정보를 찾아요.", "lookup_drug_label") == "프라네어캡슐 정보를 찾아요."


def test_thought_keeps_only_search_sentences():
    from app.services.chat import _clean_thought

    assert _clean_thought("탁센은 나프록센의 약칭이에요. 나프록센 정보를 찾을게요.", "lookup_drug_label") == "나프록센 정보를 찾을게요."


class _PerDrugLLM(_PlanningLLM):
    """약 하나씩 답하게 할 때, 이번 약 이름으로 시작하는 답을 낸다 (부른 횟수를 센다)."""

    def __init__(self, *actions):
        super().__init__(*actions)
        self.answer_calls = []

    def chat_stream(self, system, turns):
        name = turns[-1].content.split("'")[1]  # "(이 중 '항응고정'에 대해서만 답해 줘)"
        self.answer_calls.append(name)
        yield f"{name}은 {name} (예시)의 효능 설명 자리예요. "
        yield "의사·약사와 상담하세요."


def test_chat_multiple_drugs_searches_each_and_answers_each(client):
    # 사진에서 고른 약 3개: 약마다 따로 찾고, 약마다 따로 답한다. 자료를 못 찾은 약(소염진퉁정)은 AI를 부르지 않는다
    from app.dependencies import web_search_dep
    from app.main import app

    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    llm = _PerDrugLLM(
        ("search_our_drugs", "해열진통정"), "answer",
        ("search_our_drugs", "항응고정"), "answer",
        ("search_our_drugs", "소염진퉁정"), ("lookup_drug_label", "소염진퉁정"),
        ("search_encyclopedia", "소염진퉁정"),
    )
    _use_llm(llm)
    names = ["해열진통정", "항응고정", "소염진퉁정"]
    body = assert_ok(
        client.post(
            "/api/v1/chat",
            json={"messages": [{"role": "user", "content": "해열진통정, 항응고정, 소염진퉁정 각각 어떤 약이야?"}], "drug_names": names},
        )
    )
    assert len(llm.plans) == 7  # 약마다 AI가 계획을 낸다 (찾은 약은 검색+답, 못 찾은 약은 세 자료 후 최대 단계에서 멈춤)
    assert llm.answer_calls == ["해열진통정", "항응고정"]  # 자료가 없는 약은 답하게 하지 않는다
    # 약마다 찾은 단계: 찾은 약은 우리 약에서 멈추고, 못 찾은 약은 세 자료를 모두 본다
    assert [(s["query"], s["tool"], s["found"]) for s in body["steps"]] == [
        ("해열진통정", "우리 약 정보 검색", True),
        ("항응고정", "우리 약 정보 검색", True),
        ("소염진퉁정", "우리 약 정보 검색", False),
        ("소염진퉁정", "식약처 약 설명서", False),
        ("소염진퉁정", "백과사전 검색", False),
    ]
    paragraphs = body["reply"].split("\n\n")
    # 머리줄 없이 AI 답 그대로 (어느 약인지는 답 흐름·순서로, 이름은 AI가 씀)
    assert paragraphs[0].startswith("해열진통정은") and paragraphs[1].startswith("항응고정은")
    assert paragraphs[2] == "소염진퉁정은 찾은 자료가 없어요. 약 이름이 맞는지 확인해 주세요."
    assert paragraphs[-1] == "자세한 건 의사나 약사와 상담하세요."  # 상담 권유는 맨 끝에 한 번만
    # 약마다 AI가 쓴 상담 권유('의사·약사와 상담하세요.')는 빠진다
    assert "의사·약사와 상담하세요." not in body["reply"]
    assert body["reply"].count("자세한 건 의사나 약사와 상담하세요.") == 1
    assert {s["product_name"] for s in body["sources"]} == {"해열진통정 500mg (예시)", "항응고정 (예시)"}


def test_chat_request_rejects_too_many_drug_names(client):
    from app.schemas.chat import MAX_DRUG_NAMES

    names = [f"약{i}정" for i in range(MAX_DRUG_NAMES + 1)]
    res = client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "이 약들 뭐야?"}], "drug_names": names})
    assert res.status_code == 422


class _NamesLLM(_StreamingLLM):
    """약 이름 뽑기 칸에는 정해 둔 이름을, 계획 칸에는 정해 둔 행동을 낸다."""

    def __init__(self, names, pieces, *actions, route=None):
        super().__init__(pieces, *actions)
        self.names, self.extract_calls = names, 0
        self.route = route

    def chat_json(self, system, turns, schema, max_tokens=None):
        if "verdict" in schema["properties"]:
            out = {"thought": "판단", "verdict": "drugs"}
            if self.route is not None:
                out["route"] = self.route
            return out
        if "drugs" in schema["properties"]:
            self.extract_calls += 1
            return {"drugs": self.names}
        return super().chat_json(system, turns, schema)


def test_typed_question_with_several_drugs_searches_each(client):
    # '지어낸약정'은 질문에 없으므로 버린다. '항응고정이랑' → 조사를 뗀다
    llm = _NamesLLM(
        ["해열진통정", "항응고정이랑", "지어낸약정"], ["해열진통정은 해열진통정 500mg (예시)의 효능 설명 자리예요."],
        ("search_our_drugs", "해열진통정"), "answer", ("search_our_drugs", "항응고정"), "answer",
    )
    _use_llm(llm)
    body = _ask(client, "해열진통정이랑 항응고정 각각 무슨 약이야?")
    assert llm.extract_calls == 1 and len(llm.plans) == 4  # 약마다 AI가 계획을 낸다 (찾은 약이라 검색+답씩)
    assert [s["query"] for s in body["steps"]] == ["해열진통정", "항응고정"]
    assert [s["anchor"] for s in body["steps"]] == ["해열진통정", "항응고정"]  # 화면 위치 고정용 약 이름
    # AI가 말하지 않은 약도 찾은 자료가 있으면 근거에 들어간다
    assert {s["product_name"] for s in body["sources"]} == {"해열진통정 500mg (예시)", "항응고정 (예시)"}


def test_multiple_drugs_search_and_answer_stepwise_in_stream(client):
    # 약마다 찾기→답을 반복한다: 약1 도구 → 약1 답 → 약2 도구 → 약2 답 (묶음 한꺼번에 찾지 않는다)
    llm = _PerDrugLLM(
        ("search_our_drugs", "해열진통정"), "answer", ("search_our_drugs", "항응고정"), "answer",
    )
    _use_llm(llm)
    events = _stream(client, "해열진통정이랑 항응고정 각각 부작용 알려줘", drug_names=["해열진통정", "항응고정"])
    assert len(llm.plans) == 4  # 약마다 AI가 계획을 낸다 (찾은 약이라 2회씩)
    tools1 = [i for i, e in enumerate(events) if e["type"] in ("tool", "tool_done") and e["step"]["query"] == "해열진통정"]
    tools2 = [i for i, e in enumerate(events) if e["type"] in ("tool", "tool_done") and e["step"]["query"] == "항응고정"]
    delta1 = next(i for i, e in enumerate(events) if e["type"] == "delta" and "해열진통정은" in (e.get("text") or ""))
    delta2 = next(i for i, e in enumerate(events) if e["type"] == "delta" and "항응고정은" in (e.get("text") or ""))
    assert tools1 and tools2
    assert max(tools1) < delta1 < min(tools2) < delta2
    assert events[-1]["type"] == "done"
    # done 응답은 블록 조립 순서(도구→답→도구→답)를 그대로 담는다
    blocks = events[-1]["response"]["blocks"]
    assert [b["kind"] for b in blocks] == ["tool", "answer", "tool", "answer"]
    # 같은 답의 블록은 같은 chat_id(uuidv7 32자리 hex)를 갖고 seq 1, 2, 3... 순서다
    chat_id = events[-1]["response"]["chat_id"]
    assert len(chat_id) == 32 and all(b["chat_id"] == chat_id for b in blocks)
    assert [b["seq"] for b in blocks] == [1, 2, 3, 4]


def test_multiple_drugs_answer_without_forced_title(client):
    # 머리줄을 붙이지 않는다: [약이름] 없이 AI 답 그대로 (어느 약인지는 답 흐름·순서로, 이름은 AI가 씀)
    llm = _PerDrugLLM(
        ("search_our_drugs", "해열진통정"), "answer", ("search_our_drugs", "항응고정"), "answer",
    )
    _use_llm(llm)
    body = assert_ok(client.post("/api/v1/chat", json={
        "messages": [{"role": "user", "content": "해열진통정이랑 항응고정 각각 부작용 알려줘"}],
        "drug_names": ["해열진통정", "항응고정"],
    }))
    assert "[[" not in body["reply"]
    assert "해열진통정은" in body["reply"] and "항응고정은" in body["reply"]
    assert [s["anchor"] for s in body["steps"]] == ["해열진통정", "항응고정"]


def test_single_drug_question_does_not_extract_names(client):
    llm = _NamesLLM(["해열진통정"], ["해열진통정은 해열진통정 500mg (예시)의 효능 설명 자리예요."], ("search_our_drugs", "해열진통정"))
    _use_llm(llm)
    _ask(client, "해열진통정 부작용 알려줘")
    assert llm.extract_calls == 0  # 약 이름 같은 낱말이 하나면 AI에게 묻지 않는다


def test_interaction_question_keeps_interaction_tool(client):
    # 병용 질문은 여러 약이 나와도 약마다 찾지 않고 병용 확인 도구가 맡는다 (판단 모델의 route가 가름)
    llm = _NamesLLM(
        ["해열진통정", "항응고정"],
        ["확인된 경고를 알려 드려요."],
        ("check_interactions", "해열진통정 항응고정"),
        route="check_interactions",
    )
    _use_llm(llm)
    body = _ask(client, "해열진통정이랑 항응고정 같이 먹어도 돼?")
    assert llm.extract_calls == 0
    assert body["tools_used"][0] == "같이 먹어도 되는지 확인"


def test_extract_drug_names_keeps_longer_overlapping_name():
    from app.prompts import PROMPTS

    MEDGEMMA = PROMPTS["medgemma"]
    from app.services.chat import extract_drug_names

    class _LLM(_NamesLLM):
        pass

    llm = _LLM(["타이레놀", "타이레놀정", "탁센"], [])
    assert extract_drug_names(llm, MEDGEMMA, "타이레놀정이랑 탁센 차이가 뭐야?") == ["타이레놀정", "탁센"]


def test_follow_up_without_names_inherits_previous_drugs(client):
    # '각각 부작용은 뭐야?'는 바로 앞 질문의 약들을 이어받아 약마다 찾는다
    llm = _NamesLLM(
        ["해열진통정", "항응고정"], ["해열진통정은 해열진통정 500mg (예시)의 부작용 설명 자리예요."],
        ("search_our_drugs", "해열진통정"), "answer", ("search_our_drugs", "항응고정"), "answer",
    )
    _use_llm(llm)
    messages = [
        {"role": "user", "content": "해열진통정이랑 항응고정 각각 무슨 약이야?"},
        {"role": "assistant", "content": "해열진통정은 … 항응고정은 …"},
        {"role": "user", "content": "각각 부작용은 뭐야?"},
    ]
    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert llm.extract_calls == 1
    assert [s["query"] for s in body["steps"]] == ["해열진통정", "항응고정"]
    assert {s["section_type"] for s in body["sources"]} == {"부작용"}


def test_without_consult_keeps_other_sentences():
    from app.services.chat import _without_consult

    part = "가약은 두통에 써요. 자세한 건 의사나 약사와 상담하세요.\n\n이 약을 쓰는 방법은 처방한 의사나 약사의 안내를 따르세요."
    assert _without_consult(part) == "가약은 두통에 써요."
    # 증상과 함께 알리라는 문장은 남긴다
    assert _without_consult("발진이 나타나면 바로 의사나 약사에게 알리세요.") == "발진이 나타나면 바로 의사나 약사에게 알리세요."
    # 앞에 말이 붙은 상담 권유도 뺀다 (실측 중복 안내)
    assert _without_consult("약을 복용하기 전에는 반드시 의사나 약사와 상담해 주세요.") == ""
    assert _without_consult("약물 상호작용에 대해 궁금한 점은 의사나 약사에게 문의해 주세요.") == ""
    assert _without_consult("가약은 두통에 써요. 의사나 약사와 상담해 주세요.") == "가약은 두통에 써요."


def test_without_part_notes_dedupes_shared_notes():
    from app.rules.chat_guard import UNVERIFIED_NOTE
    from app.services.chat import _without_part_notes

    part, notes = _without_part_notes(f"가약은 두통에 써요.\n\n{UNVERIFIED_NOTE}")
    assert part == "가약은 두통에 써요."
    assert notes == [UNVERIFIED_NOTE]
    part, notes = _without_part_notes("근거만으로 쓴 답이에요.")
    assert part == "근거만으로 쓴 답이에요." and notes == []


class _SummaryOnlyWeb(WebSearchProvider):
    """부작용 내용이 없는 백과사전 요약만 주는 가짜 (네이버 지식백과 요약처럼)."""

    def search(self, query, max_results):
        from app.providers.web_search.base import WebResult

        return [WebResult(title="모르는약정 - 백과사전", url="https://example.com/x", snippet="모르는약정은 해열진통제로 쓰는 의약품이다.")]


def test_side_effect_question_without_side_effect_sources_skips_ai(client):
    # 백과사전 요약에는 부작용 내용이 없다 → AI에게 묻지 않고 '찾은 자료에 없어요'
    from app.dependencies import web_search_dep
    from app.main import app

    app.dependency_overrides[web_search_dep] = lambda: _SummaryOnlyWeb()
    body = _ask(client, "모르는약정 부작용 알려줘")
    assert body["tools_used"][-1] == "백과사전 검색"
    assert body["reply"] == "부작용은 찾은 자료에 없어요. 약 포장의 설명서를 보시거나 의사·약사에게 확인해 주세요."
    assert body["web_sources"]  # 찾은 자료는 그대로 보여 준다


def test_missing_topics_ignores_no_section_line():
    from app.services.chat_tools import missing_topics

    assert missing_topics("타이레놀 부작용 알려줘", "- 효능: 해열\n- 부작용: 이 자료에는 부작용 항목이 없습니다.") == ["부작용"]
    assert missing_topics("타이레놀 부작용 알려줘", "- 부작용: 발진") == []
    assert missing_topics("타이레놀 뭐야?", "- 효능: 해열") == []  # 콕 집어 묻지 않으면 보지 않는다


def test_is_overview_only_for_whole_drug_questions():
    from app.services.chat import is_overview

    assert is_overview("프라네어캡슐")
    assert is_overview("타이레놀 뭐야?")
    assert is_overview("판콜에이내복액, 타이레놀 각각 어떤 약이야?")
    assert not is_overview("프라네어캡슐 부작용 알려줘")
    assert not is_overview("타이레놀 먹으면 졸려?")


def test_overview_question_asks_for_longer_answer(client):
    llm = _PlanningLLM("search_our_drugs")
    _use_llm(llm)
    _ask(client, "해열진통정")
    assert "5-8 sentences" in llm.systems[-1] and "3-5 sentences" not in llm.systems[-1]

    llm = _PlanningLLM("search_our_drugs")
    _use_llm(llm)
    _ask(client, "해열진통정 부작용 알려줘")
    assert "3-5 sentences" in llm.systems[-1] and "5-8 sentences" not in llm.systems[-1]


def test_chat_uses_prompts_of_chat_model():
    from app.prompts import prompts_for
    from app.prompts import PROMPTS

    MEDGEMMA = PROMPTS["medgemma"]

    assert prompts_for("medgemma") is MEDGEMMA
    assert prompts_for("다른-모델") is None


def test_chat_refuses_model_without_prompts(client, monkeypatch):
    # 기본 모델용 프롬프트가 없으면, 다른 모델용 프롬프트를 그대로 쓰지 않고 오류를 낸다
    import app.dependencies as deps

    monkeypatch.setattr(deps, "prompts_for", lambda name: None)
    res = client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "타이레놀 뭐야?"}]})
    assert_error(res, 500, "PROMPTS_NOT_FOUND")


def test_http_chat_with_chosen_model(client, monkeypatch):
    # 질문 세트(--model)처럼 HTTP 채팅도 모델을 고를 수 있고, 등록 안 된 모델은 422
    from app.routers import chat as chat_router

    chosen = []
    real = chat_router.chat_model_parts

    def spy(settings, model=None):
        chosen.append(model)
        return real(settings, model)

    monkeypatch.setattr(chat_router, "chat_model_parts", spy)
    question = [{"role": "user", "content": "타이레놀 부작용 알려줘"}]
    assert_ok(client.post("/api/v1/chat", json={"messages": question, "model": "medgemma2"}))
    assert chosen == ["medgemma2"]
    assert_ok(client.post("/api/v1/chat", json={"messages": question}))
    assert chosen == ["medgemma2"]  # 비우면 기본 모델(고르기 없음)
    assert_error(client.post("/api/v1/chat", json={"messages": question, "model": "없는모델"}), 422, "MODEL_NOT_FOUND")



class _OverviewLLM(_PlanningLLM):
    """도구 고르기는 정해 둔 대로, 항목별 정리 칸은 정해 둔 값으로 채우는 가짜 LLM."""

    def __init__(self, fields, *actions):
        super().__init__(*actions)
        self.fields, self.overview_calls = fields, 0

    def chat_json(self, system, turns, schema, max_tokens=None):
        if "common_side_effects" in schema["properties"]:
            self.overview_calls += 1
            return self.fields
        return super().chat_json(system, turns, schema, max_tokens)


def test_overview_question_answers_with_labeled_lines(client):
    # 식약처 mock(종합감기정 (예시)) 자료로 항목별 정리. AI는 칸만 채우고 글은 쓰지 않는다
    fields = {
        "efficacy": ["감기 증상 완화"], "usage": "", "avoid": [], "caution": [],
        "common_side_effects": ["졸음", "입마름", "변비"],  # '변비'는 근거에 없어 뺀다
        "serious_side_effects": [], "key_points": [], "interactions": [], "special": [],
    }
    llm = _OverviewLLM(fields, "lookup_drug_label")
    _use_llm(llm)
    body = _ask(client, "종합감기정")
    assert llm.overview_calls == 1 and llm.systems == []
    assert "- **효능**: 감기 증상 완화에 쓰는 약이에요.\n\n- **흔한 부작용**: 졸음, 입마름 등" in body["reply"]
    assert "변비" not in body["reply"]


def test_overview_falls_back_to_prose_when_fields_empty(client):
    llm = _OverviewLLM({}, "lookup_drug_label")
    _use_llm(llm)
    body = _ask(client, "종합감기정")
    assert llm.overview_calls == 1 and llm.systems and "효능:" not in body["reply"]


def test_specific_question_does_not_use_overview(client):
    llm = _OverviewLLM({}, "lookup_drug_label")
    _use_llm(llm)
    _ask(client, "감기약 부작용 알려줘")
    assert llm.overview_calls == 0


def test_interaction_uses_ingredient_names_from_question(client):
    # 실측: '와파린이랑 아스피린 같이 먹어도 돼?'에 "확인된 경고가 없어요"로 끝남.
    # 우리 약 이름과 안 맞아도 질문 낱말이 규칙의 성분 이름이면 성분으로 보고 판정한다
    llm = _PlanningLLM("check_interactions")
    _use_llm(llm)
    body = _ask(client, "와파린이랑 아스피린 같이 먹어도 돼?")
    assert body["steps"][0]["found"]
    assert "병용금기" in llm.systems[-1] and "와파린" in llm.systems[-1] and "아스피린" in llm.systems[-1]


def test_interaction_without_warning_then_label_by_planner(client):
    # 질문의 약에 대한 경고를 못 찾으면 플래너가 다음 자료(식약처 설명서)를 고른다
    llm = _PlanningLLM("check_interactions", ("lookup_drug_label", "해열진통정"))
    _use_llm(llm)
    body = _ask(client, "해열진통정이랑 감기약 같이 먹어도 돼?")
    assert not body["steps"][0]["found"]
    assert body["tools_used"][1] == "식약처 약 설명서"
    assert "확인된 경고가 없" not in body["reply"]


def test_interaction_warning_is_added_when_ai_says_no_warning(client, my_meds):
    # 실측: 근거에 병용금기가 있는데 AI가 "확인된 경고가 없어요"라고 답함 → 규칙이 경고 문장을 앞에 넣고 그 문장은 뺀다
    class NoWarningLLM(_PlanningLLM):
        def chat(self, system, turns):
            self.systems.append(system)
            return "확인된 경고가 없어요. 의사 또는 약사와 상담하세요."

    llm = NoWarningLLM("check_interactions")
    _use_llm(llm)
    body = _ask(client, "와파린이랑 아스피린 같이 먹어도 돼?", my_meds)
    assert body["reply"].startswith("와파린과 아스피린은 함께 먹으면 안 되는 조합(병용금기)으로 등록돼 있어요.")
    assert "경고가 없" not in body["reply"]
    # 내 약을 묻지 않았으면 내 약(해열진통정)을 섞지 않는다
    assert "해열진통정" not in llm.systems[-1]


def test_agent_does_not_repeat_whole_question_tools(client, my_meds):
    # 병용·내 약·음식 도구는 질문 전체로 동작해 검색어만 바꿔 다시 불러도 결과가 같다 — 한 번만 부른다
    # (실측: '엘리퀴스랑 같이 먹으면 안되는거있어?'에 병용 확인을 세 번 부름)
    llm = _PlanningLLM(("check_interactions", "엘리퀴스"), ("check_interactions", "엘리퀴스 병용"), ("check_interactions", "아픽사반"))
    _use_llm(llm)
    body = _ask(client, "해열진통정이랑 같이 먹으면 안되는거있어?")
    assert body["tools_used"].count("같이 먹어도 되는지 확인") == 1


def test_tidy_reply_drops_repeats_and_cut_tail():
    from app.services.chat import tidy_reply

    raw = "가는 약이에요. 나는 약이에요.\n가는 약이에요. 다른 문장이에요. 이 약은 아졸계와 같은 전신"
    assert tidy_reply(raw) == "가는 약이에요.\n나는 약이에요.\n다른 문장이에요."
    # 목록 항목·끝맺은 문장은 마침표가 없어도 남긴다
    assert tidy_reply("흔한 부작용이에요.\n- 두통") == "흔한 부작용이에요.\n- 두통"
    assert tidy_reply("출혈이 생길 수 있어요") == "출혈이 생길 수 있어요"
    # 약 이름 없이 프롬프트 문구만 베낀 문장은 뺀다
    assert tidy_reply("A약과 함께 복용하면 안 돼요. 확인된 경고가 없다.") == "A약과 함께 복용하면 안 돼요."


class _RepeatingLLM(_PlanningLLM):
    """답변에서 같은 문장을 계속 되풀이하는 가짜 LLM (MedGemma가 출력 한도까지 반복한 실측)."""

    def chat(self, system, turns):
        self.systems.append(system)
        return "출혈 위험이 있어요. " + "의사나 약사와 상의하세요. " * 6


def test_reply_stops_repeating_sentences(client):
    from app.rules.chat_guard import GENERAL_HEALTH_NOTE

    _use_llm(_RepeatingLLM("search_our_drugs"))
    body = _ask(client, "타이레놀 부작용 알려줘")
    # 모델 문장의 되풀이는 하나로 줄인다 (규칙이 붙이는 근거 없음 표시는 별도라 뺀다)
    assert body["reply"].split(GENERAL_HEALTH_NOTE)[0].count("상의하세요") <= 1


# ---------- 계획 중인 AI의 생각을 실시간으로 ----------
class _ThinkingStreamLLM(_PlanningLLM):
    """계획 JSON을 몇 글자씩 흘려 보내는 가짜 LLM (첫 계획만 정해 둔 생각, 그다음은 answer)."""

    def __init__(self, thought, action="lookup_drug_label", query="해열진통정"):
        super().__init__()
        self.first = {"thought": thought, "action": action, "query": query}

    def chat_json_stream(self, system, turns, schema, max_tokens=None):
        if "action" not in schema.get("properties", {}):
            yield "{}"
            return
        plan = self.first if not self.plans else {"thought": "", "action": "answer", "query": ""}
        self.plans.append(system)
        text = json.dumps(plan, ensure_ascii=False)
        for i in range(0, len(text), 3):
            yield text[i : i + 3]


def test_plan_thought_streams_word_by_word(client):
    _use_llm(_ThinkingStreamLLM("해열진통정의 부작용을 식약처 설명서에서 찾아볼게요"))
    events = _stream(client, "해열진통정 부작용 알려줘")
    thoughts = [e["text"] for e in events if e["type"] == "thought"]
    # 받은 데까지의 전체 글이 점점 길어지며 오고, 마지막은 생각 전체
    assert len(thoughts) >= 3
    assert all(b.startswith(a) for a, b in zip(thoughts, thoughts[1:]))
    assert thoughts[-1] == "해열진통정의 부작용을 식약처 설명서에서 찾아볼게요"
    # 생각은 도구를 부르기 전에 온다
    kinds = [e["type"] for e in events]
    assert kinds.index("thought") < kinds.index("tool")


def test_plan_thought_stream_stops_at_conclusion(client):
    # 찾는다는 말이 없는 단정 문장, 결론처럼 보이는 말은 실시간으로도 보이지 않는다
    _use_llm(_ThinkingStreamLLM("해열진통정은 진통제예요. 설명서를 찾아볼게요. 같이 먹어도 괜찮아 보여요 정말로"))
    events = _stream(client, "해열진통정 콜라랑 먹어도 돼?")
    thoughts = [e["text"] for e in events if e["type"] == "thought"]
    assert thoughts
    assert not any("괜찮" in t for t in thoughts)
    # 끝난 단정 문장('진통제예요.')은 다음 문장이 오면 사라진다
    assert "진통제예요" not in thoughts[-1] and "찾아볼게요" in thoughts[-1]


def test_partial_thought_reads_unfinished_json():
    from app.services.chat import _partial_thought, _visible_thought

    assert _partial_thought('{"thou') is None
    assert _partial_thought('{"thought": "약을 찾') == ("약을 찾", False)
    assert _partial_thought('{"thought": "\\"타이\\" 찾기", "action') == ('"타이" 찾기', True)
    # 끝나지 않은 마지막 낱말은 기다린다 ('없' → '없습니다'가 반쯤 보이지 않게)
    assert _visible_thought("설명서에서 찾", False) == "설명서에서"
    assert _visible_thought("정보가 없습니다 그래서", False) is None


def test_label_lookup_skips_food_words():
    # '콜라'로 식약처를 찾으면 콜라잘캡슐이 걸린다 — 음식 낱말은 약 이름 검색에 넣지 않는다
    from app.services.chat_tools import lookup_drug_label

    seen = []

    class Label:
        def lookup(self, query, max_results=3):
            seen.append(query)
            return []

    class Ctx:
        label, search_text, found_labels = Label(), "타이레놀 콜라랑 같이 먹어도 돼?", []

    lookup_drug_label(Ctx())
    assert seen == ["타이레놀 같이 먹어도 돼?"]
    Ctx.search_text = "콜라"
    seen.clear()
    assert lookup_drug_label(Ctx()).observation == "" and seen == []


def test_overview_streams_field_names_not_contents(client):
    # 항목별 정리 칸을 받는 동안 '지금 채우는 칸 이름'만 알리고, 검사 전 칸 내용(근거 없는 '변비')은 보내지 않는다
    fields = {
        "efficacy": ["감기 증상 완화"], "usage": "", "avoid": [], "caution": [],
        "common_side_effects": ["졸음", "입마름", "변비"],
        "serious_side_effects": [], "key_points": [], "interactions": [], "special": [],
    }

    class StreamingOverviewLLM(_OverviewLLM):
        def chat_json_stream(self, system, turns, schema, max_tokens=None):
            if "common_side_effects" not in schema["properties"]:
                yield from super().chat_json_stream(system, turns, schema, max_tokens)
                return
            self.overview_calls += 1
            text = json.dumps(self.fields, ensure_ascii=False)
            for i in range(0, len(text), 5):
                yield text[i : i + 5]

    _use_llm(StreamingOverviewLLM(fields, "lookup_drug_label"))
    events = _stream(client, "종합감기정")
    progress = [e["message"] for e in events if e["type"] == "answering"]
    assert "효능 정리하는 중 (1/9)" in progress and "임부·어린이·고령자 정리하는 중 (9/9)" in progress
    assert not any("변비" in json.dumps(e, ensure_ascii=False) for e in events)
    assert "- **흔한 부작용**: 졸음, 입마름 등" in events[-1]["response"]["reply"]


def test_rank_prefers_asked_form_then_tablet():
    # 실측: '타이레놀정500밀리그람 뭐야?'에 AI가 '타이레놀 정 500mg'으로 찾아 가루약 타이레놀산이 먼저 나옴
    from types import SimpleNamespace

    from app.services.chat_tools import _rank, asked_form

    tab = SimpleNamespace(product_name="타이레놀정500밀리그람(아세트아미노펜)")
    powder = SimpleNamespace(product_name="타이레놀산500밀리그램(아세트아미노펜)")
    words = ["타이레놀"]
    assert asked_form("타이레놀정500밀리그람 뭐야?") == "정" and asked_form("타이레놀 정 500mg") == "정"
    assert asked_form("정말 괜찮아?") is None
    assert sorted([powder, tab], key=lambda d: _rank(d, words, "정"))[0] is tab
    assert sorted([tab, powder], key=lambda d: _rank(d, words, "산"))[0] is powder


def test_tidy_reply_cuts_fabricated_user_turns():
    """AI가 지어낸 '사용자:' 줄부터는 최종 답에 넣지 않는다."""
    from app.services.chat import tidy_reply

    raw = "출혈이 생길 수 있어요.\n\n사용자: 이 약이 안전하나요?\n\n와파린은 일반적으로 안전하지만 주의해요."
    assert tidy_reply(raw) == "출혈이 생길 수 있어요."


def test_tidy_reply_drops_copied_tool_result():
    """AI가 옮겨 적은 도구 결과 줄은 최종 답에서 빠진다 (잘린 마지막 줄 포함)."""
    from app.services.chat import tidy_reply

    raw = (
        "목이 아프고 열이 날 때 쓰는 약으로 사리돈에이정이 있어요.\n\n"
        "[증상으로 약 찾기] 식약처 e약은요에서 효능에 '인후통·발열'이 적힌 약 5개. "
        "사리돈에이정: 이 약은 두통, 치통 등에 사용해요. 이브큐레이디연질캡슐: 이 약은 두통, 생"
    )
    assert tidy_reply(raw) == "목이 아프고 열이 날 때 쓰는 약으로 사리돈에이정이 있어요."


def test_chat_record_import_request_gets_links(client):
    """진료정보를 내 정보에 넣고 싶다고 하면 판단 verdict로 가져오기·내 정보 화면 버튼을 붙인다."""
    _use_llm(_JudgeLLM(verdict="import"))
    body = assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "진료정보 내 정보에 넣고 싶어"}]}))
    assert "내 정보" in body["reply"]
    assert [link["page"] for link in body["links"]] == ["medications_import", "medications"]


def test_record_import_rule_skips_record_questions():
    """이미 넣은 기록을 묻는 질문은 안내로 돌리지 않는다 (내 기록 도구가 답함)."""
    from app.rules.symptoms import wants_record_import

    assert wants_record_import("심평원 pdf 올리고 싶은데")
    assert wants_record_import("처방 내역 저장하고 싶어")
    assert not wants_record_import("내 정보에 있는 약 알려줘")
    assert not wants_record_import("내 정보에 등록된 약 뭐야")
    assert not wants_record_import("진료 기록 가져와서 언제 병원 갔는지 알려줘")
    assert not wants_record_import("내가 최근에 먹었던 약은 언제 먹었던 약이야?")
