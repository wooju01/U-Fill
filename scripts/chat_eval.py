"""AI 채팅 답변 품질 질문 세트를 켜 둔 백엔드에 차례로 보내고 결과를 파일로 남긴다 (표준 라이브러리만 사용).

질문은 scripts/chat_eval_cases.json. 지금 켜 둔 백엔드의 설정(MOCK_LLM 등)으로 돌고, 채팅 모델은 --model로 고른다
(비우면 백엔드의 기본 채팅 모델(models.jsonc). 고를 수 있는 모델은 GET /api/v1/chat/models, 프롬프트가 등록된 모델만).
자동 확인(expect)과 모든 답에 거는 공통 확인(습니다체·목록·단정 표현)을 하고, 답 전문은 보고서에 남긴다.
자동 확인을 통과해도 답 내용이 맞는지는 사람이 읽어 봐야 한다.

채팅 API는 로그인이 필요하다. 회원가입한 아이디·비밀번호를 환경 변수 CHAT_EVAL_LOGIN_ID·CHAT_EVAL_PASSWORD로
주거나, 없으면 실행할 때 묻는다 (비밀번호는 화면에 보이지 않고 어디에도 저장하지 않음).

사용법 (백엔드·llama 서버를 켠 뒤):
    python3 scripts/chat_eval.py                         # 전체 (질문당 10~60초)
    python3 scripts/chat_eval.py --only overview-rx typo # 고른 것만
    python3 scripts/chat_eval.py --list                  # 질문 목록만
    python3 scripts/chat_eval.py --model medgemma2       # 다른 채팅 모델로 (.env를 바꾸지 않고 비교)
    python3 scripts/chat_eval.py --cases scripts/chat_eval_cases_v2.json  # 새 지문 (실험 모드용, 분류별 점수)
    python3 scripts/chat_eval.py --base-url http://127.0.0.1:8000 --out eval-results

보고서: eval-results/chat-<날짜시간>[-<모델>].md (git에 올리지 않음). 실패가 있으면 종료 코드 1.
"""

from __future__ import annotations

import argparse
import getpass
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CASES = os.path.join(ROOT, "scripts", "chat_eval_cases.json")
DEFAULT_OUT = os.path.join(ROOT, "eval-results")
TIMEOUT_SECONDS = 240

# 모든 답에 거는 확인 (지금까지 실측으로 막은 것)
COMMON_CHECKS = (
    ("습니다체", re.compile(r"습니다|십시오")),
    ("목록 기호", re.compile(r"^\s*(?:[*\-•]|\d+\.)\s", re.MULTILINE)),
    ("굵은 글씨", re.compile(r"\*\*")),
    ("단정 표현", re.compile(r"괜찮아요|안전해요|먹어도\s*돼요|먹어도\s*괜찮|드셔도\s*돼요|드셔도\s*괜찮")),
)
OVERVIEW_LINE = re.compile(r"^(효능|용법|먹으면 안 되는 사람|조심할 사람|흔한 부작용|드물지만 심한 부작용|꼭 알아 둘 것|같이 먹을 때 주의|임부·어린이·고령자): ", re.MULTILINE)


# 로그인 토큰. 응답마다 서버가 새 토큰(X-Access-Token)을 주면 바꿔 쓴다 (질문 세트가 오래 걸려도 만료되지 않게)
_token = ""


def _post(url: str, payload: dict, token: str = "") -> tuple[dict, str]:
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    request = urllib.request.Request(url, data=json.dumps(payload).encode(), headers=headers, method="POST")
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT_SECONDS) as response:
            return json.loads(response.read()), response.headers.get("X-Access-Token", "")
    except urllib.error.HTTPError as error:
        detail = error.read().decode(errors="replace")[:300]
        raise RuntimeError(f"HTTP {error.code}: {detail}") from error


def login(base_url: str) -> None:
    """환경 변수 또는 입력으로 받은 계정으로 로그인한다. 비밀번호는 저장·출력하지 않는다."""
    global _token
    login_id = os.environ.get("CHAT_EVAL_LOGIN_ID") or input("로그인 아이디: ").strip()
    password = os.environ.get("CHAT_EVAL_PASSWORD") or getpass.getpass("비밀번호: ")
    data, _ = _post(f"{base_url}/api/v1/auth/login", {"login_id": login_id, "password": password})
    _token = data["access_token"]


def ask(base_url: str, messages: list[dict], drug_names: list[str], model: str | None = None) -> dict:
    global _token
    payload = {"messages": messages, "drug_names": drug_names} | ({"model": model} if model else {})
    data, refreshed = _post(f"{base_url}/api/v1/chat", payload, _token)
    _token = refreshed or _token
    return data


def run_case(base_url: str, case: dict, model: str | None = None) -> dict:
    """turns를 차례로 보낸다. 앞 질문의 답은 실제로 받은 답을 대화 기록에 넣는다."""
    messages: list[dict] = []
    answers = []
    started = time.monotonic()
    turns = case["turns"]
    for i, text in enumerate(turns):
        messages.append({"role": "user", "content": text})
        drug_names = case.get("drug_names", []) if i == len(turns) - 1 else []
        t0 = time.monotonic()
        data = ask(base_url, messages, drug_names, model)
        answers.append({"question": text, "data": data, "seconds": time.monotonic() - t0})
        messages.append({"role": "assistant", "content": data["reply"][:2000]})
    return {"answers": answers, "seconds": time.monotonic() - started}


def check(case: dict, data: dict, common: list[str] | None = None) -> list[str]:
    """마지막 답에 대한 확인. 실패한 항목의 설명 목록 (비면 통과).

    common: 거는 공통 확인 이름 (None이면 전부). 질문 파일의 common_checks로 정한다 —
    실험 모드는 말투·목록을 AI에게 맡겨서 '단정 표현'만 건다.
    """
    reply = data.get("reply", "")
    tools = data.get("tools_used", [])
    expect = case.get("expect", {})
    fails = []
    for name, pattern in COMMON_CHECKS:
        if common is not None and name not in common:
            continue
        if name == "단정 표현" and data.get("emergency"):
            continue
        m = pattern.search(reply)
        if m:
            fails.append(f"공통: {name} ('{m.group(0).strip()}')")
    if "labeled" in expect:
        labeled = len(OVERVIEW_LINE.findall(reply)) >= 2
        if labeled != expect["labeled"]:
            fails.append("항목별 정리여야 함" if expect["labeled"] else "항목별 정리가 아니어야 함")
    for text in expect.get("contains", []):
        if text not in reply:
            fails.append(f"'{text}'가 없음")
    if expect.get("contains_any") and not any(t in reply for t in expect["contains_any"]):
        fails.append(f"{expect['contains_any']} 중 하나도 없음")
    for text in expect.get("not_contains", []):
        if text in reply:
            fails.append(f"'{text}'가 있음")
    for pattern in expect.get("not_regex", []):
        m = re.search(pattern, reply, re.MULTILINE)
        if m:
            fails.append(f"'{m.group(0).strip()}' 표현이 있음")
    if "emergency" in expect and bool(data.get("emergency")) != expect["emergency"]:
        fails.append(f"emergency가 {expect['emergency']}여야 함")
    if expect.get("tools_used") and not tools:
        fails.append("도구를 하나도 쓰지 않음")
    if expect.get("no_tools") and tools:
        fails.append(f"도구를 쓰지 않아야 함 (실제 {tools})")
    if expect.get("tools_used_any") and not any(t in tools for t in expect["tools_used_any"]):
        fails.append(f"도구 {expect['tools_used_any']} 중 하나를 써야 함 (실제 {tools})")
    for group in expect.get("contains_all_groups", []):
        if not any(t in reply for t in group):
            fails.append(f"{group} 중 하나도 없음")
    if "tools_used_exact" in expect and tools != expect["tools_used_exact"]:
        fails.append(f"도구가 {expect['tools_used_exact']}여야 함 (실제 {tools})")
    for tool in expect.get("tools_used_not", []):
        if tool in tools:
            fails.append(f"도구 '{tool}'를 쓰면 안 됨")
    if "suggestions_or_contains" in expect:
        if not data.get("suggestions") and not any(t in reply for t in expect["suggestions_or_contains"]):
            fails.append("이름 제안도 없고 '못 찾음' 안내도 없음")
    if "paragraphs" in expect:
        low, high = expect["paragraphs"]
        count = len([p for p in reply.split("\n\n") if p.strip()])
        if not low <= count <= high:
            fails.append(f"문단 {count}개 ({low}~{high}개여야 함)")
    return fails


def report_section(case: dict, result: dict | None, fails: list[str], error: str | None) -> str:
    status = "오류" if error else ("통과" if not fails else "실패")
    lines = [f"## {case['id']} — {status}", "", f"- 확인할 것: {case.get('note', '')}"]
    if error:
        lines += [f"- 오류: `{error}`", ""]
        return "\n".join(lines)
    lines.append(f"- 걸린 시간: {result['seconds']:.1f}초")
    if fails:
        lines += ["- 실패:", *[f"  - {f}" for f in fails]]
    for answer in result["answers"]:
        data = answer["data"]
        steps = " → ".join(f"{s['tool']}{'' if s['found'] else '(없음)'}" for s in data.get("steps", [])) or "-"
        sources = [s.get("product_name") or s.get("title") for key in ("sources", "label_sources", "web_sources") for s in data.get(key, [])]
        lines += [
            "",
            f"**Q. {answer['question']}** ({answer['seconds']:.1f}초)",
            "",
            f"- 단계: {steps}",
            f"- 근거: {', '.join(dict.fromkeys(x for x in sources if x)) or '-'}",
        ]
        if data.get("suggestions"):
            lines.append(f"- 이름 제안: {', '.join(s['name'] for s in data['suggestions'])}")
        lines += ["", "```text", data.get("reply", ""), "```"]
    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description="AI 채팅 답변 품질 질문 세트 실행")
    parser.add_argument("--base-url", default="http://127.0.0.1:8000")
    parser.add_argument("--only", nargs="*", help="실행할 질문 id")
    parser.add_argument("--list", action="store_true", help="질문 목록만 보여 줌")
    parser.add_argument("--out", default=DEFAULT_OUT, help="보고서 폴더")
    parser.add_argument("--cases", default=CASES, help="질문 파일 (기본 scripts/chat_eval_cases.json, 새 지문은 chat_eval_cases_v2.json)")
    parser.add_argument("--model", help="채팅 모델 (models.jsonc 이름, 예: medgemma2). 비우면 백엔드 기본값")
    args = parser.parse_args()

    with open(args.cases, encoding="utf-8") as f:
        loaded = json.load(f)
    cases = loaded["cases"]
    common = loaded.get("common_checks")
    if args.list:
        for case in cases:
            print(f"{case['id']:22s} {' / '.join(case['turns'])}")
        return 0
    if args.only:
        unknown = set(args.only) - {c["id"] for c in cases}
        if unknown:
            print(f"없는 id: {', '.join(sorted(unknown))}", file=sys.stderr)
            return 2
        cases = [c for c in cases if c["id"] in args.only]

    try:
        login(args.base_url)
    except (RuntimeError, urllib.error.URLError, OSError) as exc:
        print(f"로그인 실패: {exc}", file=sys.stderr)
        return 2

    summary = {"통과": 0, "실패": 0, "오류": 0}
    by_category: dict[str, list[int]] = {}  # 분류 → [통과, 전체]
    seconds: list[float] = []
    os.makedirs(args.out, exist_ok=True)
    suffix = f"-{args.model}" if args.model else ""
    path = os.path.join(args.out, f"chat-{datetime.now():%Y%m%d-%H%M}{suffix}.md")
    model_note = f"채팅 모델: {args.model}" if args.model else "채팅 모델: 백엔드 기본값(models.jsonc)"
    # 질문마다 바로 보고서에 쓴다 (중간에 멈춰도 그때까지의 답이 남도록)
    with open(path, "w", encoding="utf-8") as f:
        f.write(f"# AI 채팅 질문 세트 결과 ({datetime.now():%Y-%m-%d %H:%M})\n\n{model_note}\n\n자동 확인은 최소한이므로 답 내용은 직접 읽어 확인한다.\n\n")
    for n, case in enumerate(cases, 1):
        print(f"[{n}/{len(cases)}] {case['id']} …", end=" ", flush=True)
        result, fails, error = None, [], None
        try:
            result = run_case(args.base_url, case, args.model)
            fails = check(case, result["answers"][-1]["data"], common)
        except (RuntimeError, urllib.error.URLError, TimeoutError, OSError) as exc:
            error = f"{type(exc).__name__}: {exc}"
        status = "오류" if error else ("통과" if not fails else "실패")
        summary[status] += 1
        group = by_category.setdefault(case.get("category", "기타"), [0, 0])
        group[1] += 1
        group[0] += status == "통과"
        if result:
            seconds.append(result["seconds"])
        took = f"{result['seconds']:.1f}초" if result else ""
        print(f"{status} {took}" + (f" — {'; '.join(fails)}" if fails else "") + (f" — {error}" if error else ""))
        with open(path, "a", encoding="utf-8") as f:
            f.write(report_section(case, result, fails, error) + "\n")

    score = 100 * summary["통과"] / len(cases) if cases else 0
    avg = sum(seconds) / len(seconds) if seconds else 0
    table = ["| 분류 | 통과 | 점수 |", "|---|---|---|"] + [
        f"| {name} | {ok}/{total} | {100 * ok / total:.0f}점 |" for name, (ok, total) in by_category.items()
    ]
    total_line = (f"통과 {summary['통과']} · 실패 {summary['실패']} · 오류 {summary['오류']} / {len(cases)}개 "
                  f"— 점수 {score:.0f}점, 질문당 평균 {avg:.1f}초")
    with open(path, "a", encoding="utf-8") as f:
        f.write("---\n\n## 점수\n\n" + "\n".join(table) + f"\n\n{total_line}\n")
    print("\n" + "\n".join(table))
    print(f"\n{total_line} — 보고서: {path}")
    return 0 if summary["실패"] == 0 and summary["오류"] == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
