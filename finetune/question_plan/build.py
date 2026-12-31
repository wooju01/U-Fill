"""질문 정리 학습 데이터 만들기: data/seed.jsonl(정답) → data/train_text.jsonl·data/eval_text.jsonl.

학습 도구의 채팅 템플릿에 맡기지 않고, **llama 서버가 앱 요청으로 실제로 만드는 글자 그대로** prompt·completion을 만든다
(2026-12-28 실측, 동료분 파인튜닝에서 생각 트리거가 학습·서빙에서 달라 빈 응답이 쏟아진 문제를 피하려고).

- prompt: 앱의 질문 정리 호출(`chat_json(no_think=True)`·`chat_json_think`)은 늘 `enable_thinking: True`를 보내므로
  시스템 턴 맨 앞에 `<|think|>`가 들어간다. 서버 `/apply-template`이 만든 글자와 같다(`--check`로 확인).
- completion: 생각 예산 0으로 부르면 서버가 생각 채널을 바로 닫아 `<|channel>thought<channel|>` 뒤에 JSON이 온다.
  JSON은 모델이 원래 쓰는 모양(들여쓰기 2칸, 칸 순서 kind·keywords·form·drug_type) 그대로, 끝에 턴 닫기 `<turn|>`.
  채팅 템플릿으로 학습 답을 그리면 `<|channel>thought\\n<channel|>`(줄바꿈 있음)이 되어 실제 생성과 한 글자 다르다.
- BOS(`<bos>`)는 넣지 않는다. llama 서버와 학습 도구의 토크나이저가 앞에 붙인다 — 학습 도구에서 두 번 붙지 않는지 확인할 것.

학습은 prompt-completion 형식(TRL SFTTrainer의 `{"prompt", "completion"}`, 채팅 템플릿 적용 끔, 답(completion)에만 손실).
지시문은 백엔드의 것을 그대로 읽는다. 기본은 짧은 지시문 `REWRITE_SHORT`(2026-12-30 — 긴 `REWRITE`의 예시·규칙은 학습 데이터로 옮김),
`--prompt long`이면 예전처럼 긴 `REWRITE`. 학습한 지시문과 앱·평가가 보내는 지시문이 같아야 한다.
사용자 글도 앱과 같은 모양(앞 질문이 있으면 '앞 질문: …\\n지금 질문: …').

    cd backend && uv run python ../finetune/question_plan/build.py                 # 짧은 지시문 (기본)
    cd backend && uv run python ../finetune/question_plan/build.py --prompt long   # 긴 지시문 (예전 어댑터와 같은 조건)
    cd backend && uv run python ../finetune/question_plan/build.py --check   # 켜 둔 llama 서버의 /apply-template과 글자 비교
"""

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "backend"))

from app.prompts.symptom_search import REWRITE, REWRITE_SHORT  # noqa: E402

PROMPTS = {"short": REWRITE_SHORT, "long": REWRITE}

FIELDS = ("kind", "keywords", "form", "drug_type")
THINK_OPEN_CLOSED = "<|channel>thought<channel|>"  # 생각 예산 0일 때 서버가 실제로 내는 앞머리 (실측)
TURN_END = "<turn|>"


def user_text(row: dict) -> str:
    """앱의 symptom._ask_plan과 같은 사용자 글."""
    prev = row.get("prev", "").strip()
    return f"앞 질문: {prev}\n지금 질문: {row['q']}" if prev else row["q"]


def answer_json(row: dict) -> str:
    return json.dumps({k: row[k] for k in FIELDS}, ensure_ascii=False, indent=2)


def prompt_text(user: str, system: str) -> str:
    """MedGemma 2(Gemma 4) 템플릿, enable_thinking=True — 서버 /apply-template 결과와 같아야 한다."""
    return f"<|turn>system\n<|think|>\n{system}{TURN_END}\n<|turn>user\n{user}{TURN_END}\n<|turn>model\n"


def completion_text(row: dict) -> str:
    return f"{THINK_OPEN_CLOSED}{answer_json(row)}{TURN_END}"


def check(rows: list[dict], base_url: str, model: str, system: str) -> None:
    """서버가 앱 요청으로 만드는 prompt와 우리가 만든 prompt를 글자 단위로 견준다 (생성은 하지 않음)."""
    import httpx

    picked = [rows[0]] + [r for r in rows if r.get("prev")][:1]
    for row in picked:
        messages = [{"role": "system", "content": system}, {"role": "user", "content": user_text(row)}]
        r = httpx.post(f"{base_url}/apply-template", timeout=60, json={
            "model": model, "messages": messages, "chat_template_kwargs": {"enable_thinking": True},
        })
        r.raise_for_status()
        server, ours = r.json()["prompt"], prompt_text(user_text(row), system)
        if server == ours:
            print(f"같음: {row['id']} ({len(ours)}자)")
        else:
            at = next((i for i, (a, b) in enumerate(zip(server, ours)) if a != b), min(len(server), len(ours)))
            print(f"다름: {row['id']} {at}번째 글자부터\n  서버: {server[at - 40:at + 60]!r}\n  우리: {ours[at - 40:at + 60]!r}")
            sys.exit(1)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true", help="llama 서버 /apply-template과 prompt 글자 비교")
    ap.add_argument("--server", default="http://127.0.0.1:8080", help="llama 서버 주소 (--check)")
    ap.add_argument("--model", default="medgemma2", help="models.jsonc의 모델 이름 (--check)")
    ap.add_argument("--prompt", choices=sorted(PROMPTS), default="short", help="학습 글에 넣을 지시문 (기본 short)")
    args = ap.parse_args()

    rows = [json.loads(line) for line in (HERE / "data" / "seed.jsonl").read_text().splitlines() if line.strip()]
    system = PROMPTS[args.prompt]
    print(f"지시문: {args.prompt} ({len(system)}자)")
    if args.check:
        check(rows, args.server, args.model, system)
        return
    out = {"train": [], "eval": [], "test": []}  # test: 학습 데이터를 보강한 뒤 새로 쓴 시험 문항 (2026-12-29)
    for row in rows:
        out[row["split"]].append({"id": row["id"], "prompt": prompt_text(user_text(row), system), "completion": completion_text(row)})
    for split, items in out.items():
        path = HERE / "data" / f"{split}_text.jsonl"
        path.write_text("".join(json.dumps(x, ensure_ascii=False) + "\n" for x in items))
        print(f"{path.name}: {len(items)}개")


if __name__ == "__main__":
    main()
