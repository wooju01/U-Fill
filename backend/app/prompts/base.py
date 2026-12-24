"""채팅 모델 하나에 맞춘 프롬프트 묶음 = 공통 프롬프트(common.py) + 그 모델의 세부 프롬프트(<모델>.py) (표준 라이브러리만 쓴다)."""

from dataclasses import dataclass, fields


def _wa(word: str) -> str:
    """'우유와', '자몽과'처럼 받침에 맞는 조사."""
    last = word[-1]
    return "과" if "가" <= last <= "힣" and (ord(last) - 0xAC00) % 28 else "와"


@dataclass(frozen=True)
class ChatPrompts:
    # backend/.env의 CHAT_MODEL (= scripts/llm-models.ini의 섹션 이름)
    model: str

    # 계획: {tools}(도구 목록), {hint}, {done} 자리를 채운다
    plan: str
    # 계획 힌트: {hints} 자리에 키워드 규칙이 고른 도구 이름
    hint: str
    # 계획 프롬프트에 넣을 도구 결과 길이 (모델 문맥 크기에 맞춘다)
    plan_observation_limit: int

    # 답변 = answer_head (+ web_rule) + [도구 결과] + answer_tail. {length} 자리에 길이 지시
    answer_head: str
    web_rule: str
    answer_tail: str
    # 증상으로 약 찾기 결과로 답할 때 덧붙이는 지시
    symptom_rule: str
    # 내 약·내 기록 결과로 답할 때 맨 끝에 붙이는 지시 (작은 모델은 끝 지시를 잘 따른다)
    record_rule: str
    # 질문한 음식(우유 등)이 찾은 자료에 없을 때 맨 끝에 붙이는 지시 ({foods}, 자료에 술 주의가 있으면 {alcohol})
    missing_food_rule: str
    missing_food_alcohol: str
    # 답변 길이: 특정 항목을 콕 집어 물을 때 / 약을 통째로 물을 때 / 여러 약 중 하나를 쓸 때
    length_short: str
    length_overview: str
    length_overview_one: str
    # 여러 약 중 하나만 쓰게 할 때 덧붙이는 지시 ({name})
    multi_one: str

    # 약을 통째로 물을 때 항목별 정리의 칸 채우기 ({context})
    overview: str

    # 인사·잡담, 앞 답변 요약(칸 채우기), 질문에서 약 이름 뽑기
    small_talk: str
    # 할 수 있는 일을 물을 때 AI가 기능 소개로 답한다 (답이 비거나 막히면 정해진 안내로 대신)
    capability: str
    # 자료를 못 찾은 몸 상태·증상 질문: 모델 자신의 의학 지식으로 일반 건강 정보 (약 이름·숫자 없이)
    general_health: str
    summary: str
    extract: str

    # 화면에 보일 모델 이름 (나중에 사용자가 시험을 마친 모델 중에서 고를 때 쓴다)
    label: str = ""
    # (실험) 도구가 다 빈손일 때 AI가 자기 지식으로 답하는 지시. 비면 예전처럼 정해진 '찾지 못했어요'
    no_source: str = ""
    # 자료에 마약류(향정 등) 표시가 있을 때 답 끝에 붙이는 지시. 위험 판단은 AI가 한다 (코드는 표시·개수만)
    narcotic_rule: str = ""
    # (2026-12-23) 증상 도구가 부작용·주의사항·상호작용 글에서 찾은 결과로 답할 때 symptom_rule 대신 쓰는 지시 ({section})
    section_rule: str = ""
    # 증상(효능) 답에만 도구 결과 뒤 맨 끝에 붙이는 짧은 다시 말하기 (2026-12-24 — 앞쪽 지시만으로는 카드 모양을 그대로 옮겼음)
    symptom_tail: str = ""
    # (2026-12-24 시험) 증상 답을 약마다 따로 쓸 때: 첫머리·끝맺음 지시({names}, 약 카드는 주지 않음)와
    # 약 하나의 목록 줄·주의 줄 지시({card}). 비어 있으면 예전처럼 한 번에 쓴다
    symptom_intro: str = ""
    symptom_drug: str = ""
    symptom_caution_note: str = ""  # 약 종류의 주의 질문일 때 ({drug_type})
    symptom_type_note: str = ""  # 약 종류의 부작용 질문일 때 symptom_intro·symptom_drug 뒤에 붙임 ({drug_type})
    # (실험 브랜치) 글로 답할 때 markdown 쓰기: 화면이 그리는 것(굵은 글씨·'- ' 목록)만, 쓸지는 AI가 정함
    length_markdown: str = ""
    length_whole_drug: str = ""  # 실험 모드: 약을 통째로 물을 때 (칸을 정하지 않음)

    def answer(
        self,
        context: str,
        length: str,
        from_web: bool = False,
        symptom: bool = False,
        missing_foods: tuple[str, ...] | list[str] = (),
        label_alcohol: bool = False,
        records: bool = False,
        narcotic: bool = False,
        symptom_section: str = "",
    ) -> str:
        # 증상 도구 결과: 효능 글이면 증상 지시, 부작용 등 다른 항목 글이면 그 항목 전용 지시 — 한 지시문에 둘을 섞으면
        # 작은 모델이 본문('약 이름 + 용도')을 따라 부작용 목록을 통째로 옮겼음 (2026-12-23 실측 chat-1356)
        rule = ""
        if symptom:
            rule = self.section_rule.format(section=symptom_section) if symptom_section and self.section_rule else self.symptom_rule
        head = self.answer_head + (self.web_rule if from_web else "") + rule
        text = (head + "[도구 결과]\n{context}" + self.answer_tail).format(context=context, length=length)
        if symptom and not symptom_section and self.symptom_tail:
            text += self.symptom_tail
        if missing_foods:
            foods = "·".join(missing_foods)
            fill = {"foods": foods, "foods_wa": foods + _wa(foods)}
            alcohol = self.missing_food_alcohol.format(**fill) if label_alcohol else ""
            text += self.missing_food_rule.format(alcohol=alcohol, **fill)
        if records:
            text += self.record_rule
        if narcotic:
            text += self.narcotic_rule
        return text


def build_prompts(model: str, label: str, plan_observation_limit: int, **overrides: str) -> ChatPrompts:
    """공통 프롬프트에 그 모델의 세부 프롬프트(다른 부분만)를 덮어써 묶음을 만든다.

    plan_observation_limit은 모델 문맥 크기에 따라 달라서 모델마다 꼭 정한다. answer_tail(도구 결과 뒤에 붙이는 끝 지시)은
    공통 한 줄을 쓰고, 꼭 필요한 모델만 세부에서 바꾼다(2026-12-16). 없는 칸 이름을 쓰면 바로 오류를 낸다(오타로 공통이 그대로 쓰이지 않게).
    """
    from app.prompts.common import COMMON

    known = {f.name for f in fields(ChatPrompts)}
    unknown = set(overrides) - known
    if unknown:
        raise ValueError(f"프롬프트 칸 이름이 아님: {', '.join(sorted(unknown))}")
    values = {**COMMON, **overrides}
    return ChatPrompts(model=model, label=label, plan_observation_limit=plan_observation_limit, **values)
