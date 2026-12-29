"""채팅에서 약국·병원을 찾는 질문 → AI 없이 지도 (rules/place_request.py)."""

import pytest

from app.rules.place_request import find_place_request, place_reply
from tests.conftest import assert_ok
from tests.test_chat import _PlanningLLM, _use_llm
from tests.test_chat_ws import _connect, _until_done, _wait_answer, token  # noqa: F401 (token은 픽스처)

P, H = ("pharmacy",), ("hospital",)
BOTH = P + H


@pytest.mark.parametrize(
    ("question", "kinds", "place"),
    [
        ("내 주변 약국 알려줘", P, ""),
        ("내주변 약국과 병원 찾아줘", BOTH, ""),
        ("내 주변 약국이랑 병원 알려줘", BOTH, ""),
        ("근처 약국", P, ""),
        ("가까운 병원 어디야?", H, ""),
        ("제일 가까운 약국 어디 있어?", P, ""),
        ("여기 근처에 약국 있어?", P, ""),
        ("우리 집 근처 병원 보여줘", H, ""),
        ("지금 문 연 약국 있어?", P, ""),
        ("근처에 지금 영업 중인 약국 알려주세요", P, ""),
        ("약국 어디 있어?", P, ""),
        ("병원에 가야 하는데 근처에 어디 있어?", H, ""),
        ("강남역 근처 약국 알려줘", P, "강남역"),
        ("강남역근처약국", P, "강남역"),
        ("강남역 약국", P, "강남역"),
        ("강남역에서 가까운 병원 찾아줘", H, "강남역"),
        ("약국 병점역 근처에 있어?", P, "병점역"),
        ("서울 시청 근처 병원", H, "서울 시청"),
        ("코엑스 주변 약국 지도로 보여줘", P, "코엑스"),
        ("수원시 영통구 병원 알려줘", H, "수원시 영통구"),
        ("역삼동에 있는 약국 찾아줘", P, "역삼동"),
        ("부산 약국 어디 있어?", P, "부산"),
        ("서울대병원 근처 약국 알려줘", P, "서울대병원"),
        ("여기서 제일 가까운 약국은 어디야?", P, ""),
        ("내 주변 약국 좀 찾아줄 수 있어?", P, ""),
        ("근처 약국 전화번호 알려줘", P, ""),
        ("아이가 열이 나는데 근처 소아과 알려줘", H, ""),
        ("감기 걸렸는데 근처 병원 알려줘", H, ""),
        ("테헤란로 152 근처 약국", P, "테헤란로 152"),
        ("약국 알려줘", P, ""),
        ("광교에 있는 약국 알려줘", P, "광교"),
        # 붙여 쓴 말 (실측: '잠실역 근처 병원알려줘'가 AI로 넘어가 오래 기다림)
        ("잠실역 근처 병원알려줘", H, "잠실역"),
        ("잠실역근처병원알려줘", H, "잠실역"),
        ("내 주변 약국알려줘", P, ""),
        ("강남역 근처 약국찾아줘", P, "강남역"),
        ("근처 약국어디야", P, ""),
        ("근처 약국있어?", P, ""),
        ("내 주변 약국이랑병원 알려줘", BOTH, ""),
        ("근처 병원좀알려줘", H, ""),
        ("근처 소아과추천해줘", H, ""),
    ],
)
def test_finds_place_questions(question, kinds, place):
    req = find_place_request(question)
    assert req is not None and (req.kinds, req.place) == (kinds, place)


@pytest.mark.parametrize(
    "question",
    [
        "근처 약국에서 타이레놀 살 수 있어?",
        "타이레놀 파는 약국 알려줘",
        "타이레놀 강남역 근처 약국",
        "약국에서 파는 감기약 알려줘",
        "이 약 약국에서 살 수 있어?",
        "언제 병원 갔는지 알려줘",
        "최근에 간 병원 어디야?",
        "내가 다니는 병원 알려줘",
        "내 병원 알려줘",
        "병원에 가야 해?",
        "머리 아픈데 병원 가야 돼?",
        "병원에서 받은 약 알려줘",
        "병원 약이랑 타이레놀 같이 먹어도 돼?",
        "근처 동물병원 알려줘",
        "거기 근처 약국은?",
        "내 정보에 있는 약국 알려줘",
        "부작용 심하면 병원 어디로 가야 해?",
        "병원",
        "약국 약사한테 물어봐야 해?",
        "내 주변 사람들이 감기 걸렸는데 약 알려줘",
        "타이레놀 부작용 알려줘",
        "타이레놀 파는 약국알려줘",
        "언제 병원갔는지 알려줘",
        "근처 동물병원알려줘",
        "부작용 심하면 병원어디로 가야 해?",
        "약국약 추천해줘",
    ],
)
def test_leaves_other_questions_to_ai(question):
    assert find_place_request(question) is None


def test_symptom_and_department_add_notes():
    req = find_place_request("머리가 아픈데 근처 병원 알려줘")
    assert req is not None and req.symptom and req.place == ""
    assert "119" in place_reply(req)
    req = find_place_request("강남역 근처 내과 알려줘")
    assert req is not None and req.department and req.kinds == H and req.place == "강남역"
    assert "진료과목" in place_reply(req) and "119" not in place_reply(req)


def test_chat_answers_with_map_without_ai(client, auth_headers):
    client.headers.update(auth_headers)
    llm = _PlanningLLM("answer")
    _use_llm(llm)
    body = assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "강남역 근처 약국 알려줘"}]}))
    assert body["place_map"] == {"place": "강남역", "kinds": ["pharmacy"]}
    assert "지도" in body["reply"] and body["emergency"] is False
    assert llm.systems == []


def test_emergency_is_not_answered_with_map(client, auth_headers):
    client.headers.update(auth_headers)
    _use_llm(_PlanningLLM("answer"))
    body = assert_ok(client.post("/api/v1/chat", json={"messages": [{"role": "user", "content": "숨을 못 쉬겠어 근처 병원 알려줘"}]}))
    assert body["place_map"] is None


def test_place_map_is_kept_in_conversation_without_location(client, auth_headers, token):  # noqa: F811
    """다시 연 대화에도 지도가 붙도록 장소 이름·종류만 남는다 (좌표 없음)."""
    ws, conn = _connect(client, token)
    try:
        conn.send_json({"type": "ask", "content": "내 주변 병원 알려줘"})
        conversation_id = conn.receive_json()["conversation_id"]
        _until_done(conn)
    finally:
        ws.__exit__(None, None, None)
    messages = _wait_answer(client, auth_headers, conversation_id)["messages"]
    stored = messages[-1]
    assert stored["status"] == "done"
    assert stored["extra"]["place_map"] == {"place": "", "kinds": ["hospital"]}
