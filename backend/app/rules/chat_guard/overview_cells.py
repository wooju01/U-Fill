"""항목별 정리의 칸 검사: 칸마다 근거 확인, 잘린 칸 잇기, 사람·용법·낱말 칸 다듬기."""


from app.rules.chat_guard.lists import _NO_SPACE


def _plain(text: str) -> str:
    return _NO_SPACE.sub("", text)


# 증상이 아닌 제목 낱말 ('3. 이상반응')
_NOT_SYMPTOM = {"이상반응", "부작용", "이상사례", "기타"}


