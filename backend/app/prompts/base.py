"""채팅 모델 하나에 맞춘 프롬프트 묶음. 모델을 바꾸면 이 묶음도 통째로 바뀐다 (표준 라이브러리만 쓴다)."""

from dataclasses import dataclass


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
    # 자료를 못 찾은 몸 상태·증상 질문: 모델 자신의 의학 지식으로 일반 건강 정보 (약 이름·숫자 없이)
    general_health: str
    summary: str
    extract: str

    def answer(
        self,
        context: str,
        length: str,
        from_web: bool = False,
        symptom: bool = False,
        missing_foods: tuple[str, ...] | list[str] = (),
        label_alcohol: bool = False,
    ) -> str:
        head = self.answer_head + (self.web_rule if from_web else "") + (self.symptom_rule if symptom else "")
        text = (head + "[도구 결과]\n{context}" + self.answer_tail).format(context=context, length=length)
        if missing_foods:
            foods = "·".join(missing_foods)
            fill = {"foods": foods, "foods_wa": foods + _wa(foods)}
            alcohol = self.missing_food_alcohol.format(**fill) if label_alcohol else ""
            text += self.missing_food_rule.format(alcohol=alcohol, **fill)
        return text
