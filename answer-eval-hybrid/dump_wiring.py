"""2-B 배선 증명: judge·extract·plan·answer의 실제 모델과 judge 프롬프트 상태를 덤프한다.

서버와 같은 env로 실행한다. 라우터의 _decision_parts 자체를 호출하므로
측정 조건(2-B: judge=medgemma, extract·plan=Qwen, answer=medgemma2)을 코드가 증명한다.
"""

import hashlib
import os
import sys

sys.path.insert(0, "/Users/ojihun/수업/U-Fill/backend-hybrid")

from app.core.config import Settings
from app.prompts import PROMPTS
from app.prompts.loader import model_defaults
from app.providers.factory import make_llm, make_planner_llm
from app.routers.chat import _decision_parts


def name(llm):
    if llm is None:
        return "None(→llm 폴백)"
    return f"{llm.model} @ {llm.base_url}"


settings = Settings()
llm = make_llm(settings)
decision, plan, judge = _decision_parts(settings, llm)
print("answer   :", name(llm))
print("extract  :", name(decision))
print("plan     :", name(plan))
print("judge    :", name(judge))
print("defaults :", model_defaults()[0])
print("U_FILL_ANSWER_TEMPERATURE:", os.getenv("U_FILL_ANSWER_TEMPERATURE", "(없음→0.2)"))
print("PLANNER_*:", settings.planner_shadow_enabled, settings.planner_base_url, settings.planner_model)
med = PROMPTS["medgemma2"]
print("judge sha256:", hashlib.sha256(med.judge.encode()).hexdigest())
print("judge keys  :", [l for l in med.judge.splitlines() if "Return JSON" in l])
print("override w4  :", "never \"general\"" in med.judge)
print("no-route   :", "Do not set a route" in med.judge)
print("models.jsonc:", end=" ")
import subprocess

print(subprocess.run(["sha256sum", "models.jsonc"], capture_output=True, text=True).stdout.strip())
