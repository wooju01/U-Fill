"""질문 정리 LoRA 학습·평가 (맥, MLX). 학습 대상은 질문 정리 JSON 하나뿐이다 (README '무엇을 학습하나').

build.py가 만든 data/train_text.jsonl의 prompt·completion을 **채팅 템플릿 없이 글자 그대로** 토큰으로 바꿔 학습한다.
mlx-lm의 기본 데이터셋(CompletionsDataset)은 채팅 템플릿을 다시 씌우므로 쓰지 않는다 — 서빙과 글자가 달라진다.

토큰 = [<bos>] + prompt + completion. 손실은 completion(`<|channel>thought<channel|>{JSON}<turn|>`)에만.
<bos>는 llama 서버도 맨 앞에 붙인다(/tokenize 실측: id 2). 토크나이저의 encode는 붙이지 않아 여기서 붙인다.

    # 환경: mlx-lm 버전 고정 (백엔드 가상환경과 따로)
    UVX="uv run --no-project --with mlx-lm==0.32.2 python"

    $UVX finetune/question_plan/train_mlx.py check                       # 토큰·손실 위치 확인 (토크나이저만 받음)
    $UVX finetune/question_plan/train_mlx.py eval                        # 베이스 점수 (MLX 조건)
    $UVX finetune/question_plan/train_mlx.py train                       # 학습 → finetune/question_plan/runs/<날짜>/
    $UVX finetune/question_plan/train_mlx.py train --resume finetune/question_plan/runs/<날짜>   # 멈춘 학습 이어 하기
    $UVX finetune/question_plan/train_mlx.py eval --adapter finetune/question_plan/runs/<날짜>

기본 베이스는 Xylolabs/medgemma-2-E4B-it-MLX-4bit(4bit, 약 5GB, QLoRA). 8bit(약 9GB, 동료분이 쓴 것)는 16GB 맥에서 학습이 빠듯해서
4bit로 정함 — 앱도 4bit(Q4_K_M)로 돌린다. 다른 베이스는 --model로, 학습·평가는 같은 베이스로 할 것. RAM 16GB면 스왑이 크니
학습 전에 다른 앱을 닫거나 재부팅할 것. 학습률은 로그의 첫 줄(learning_rate)로 확인한다(동료분: GUI 설정이 안 먹었던 일).

eval은 MLX에서 생각 예산 0과 같은 앞머리(`<|channel>thought<channel|>`) + JSON 첫머리(`{"kind": "`, JSON_HEAD)를 붙이고 greedy로 JSON을 받아 eval_plan과 같은 채점을 한다.
llama.cpp 서빙(GGUF Q4·JSON 문법 강제)과 조건이 달라 **학습 판단용 1차 점수**이고, 최종 비교는 GGUF로 바꾼 뒤 eval_plan.py로 한다.
"""

import argparse
import json
import math
import random
import sys
import time
from datetime import datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(ROOT / "backend"))

BASE = "Xylolabs/medgemma-2-E4B-it-MLX-4bit"
BOS_ID = 2
THINK_PREFIX = "<|channel>thought<channel|>"  # build.THINK_OPEN_CLOSED와 같음
TURN_END = "<turn|>"
# eval에서 답 맨 앞을 정해 줌. llama.cpp는 JSON 스키마 문법으로 '{' 다음 첫 칸(kind)부터 강제하는데 MLX에는 그게 없어,
# 베이스 모델이 <channel|> 뒤에 영어 생각 글을 이어 써서 66문항 모두 JSON이 아니었음(2026-12-28 실측).
# 학습 정답의 첫 글자들(build.completion_text: 들여쓰기 2칸)과 같게 맞춘다. C(베이스)·D(어댑터) 모두 같은 앞머리라 공정하다.
JSON_HEAD = '{\n  "kind": "'


def read_jsonl(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def split_valid(rows: list[dict], ratio: float, seed: int) -> tuple[list[dict], list[dict]]:
    """학습 데이터에서 검증용(학습 중 손실만 봄)을 뗀다. 평가 문항(eval_text)은 학습에 쓰지 않고 끝 점수에만."""
    rows = sorted(rows, key=lambda r: r["id"])
    random.Random(seed).shuffle(rows)
    n = max(1, round(len(rows) * ratio))
    return rows[n:], rows[:n]


class RawCompletions:
    """prompt·completion을 템플릿 없이 그대로. process → (토큰, completion 시작 위치)."""

    def __init__(self, rows: list[dict], tokenizer):
        self._rows, self.tok = rows, tokenizer

    def encode(self, row: dict) -> tuple[list[int], int]:
        p = self.tok.encode(row["prompt"], add_special_tokens=False)
        c = self.tok.encode(row["completion"], add_special_tokens=False)
        return [BOS_ID] + p + c, 1 + len(p)

    def process(self, row: dict):
        return self.encode(row)

    def __getitem__(self, i):
        return self._rows[i]

    def __len__(self):
        return len(self._rows)


def cmd_check(args) -> None:
    """모델 없이 토크나이저로 학습 글 모양을 확인한다."""
    from transformers import AutoTokenizer

    tok = AutoTokenizer.from_pretrained(args.model)
    rows = read_jsonl(HERE / "data" / "train_text.jsonl")
    ds = RawCompletions(rows, tok)
    lens, bad = [], 0
    for r in rows:
        ids, off = ds.encode(r)
        lens.append(len(ids))
        pieces = tok.convert_ids_to_tokens(ids[off:off + 3])
        if pieces != ["<|channel>", "thought", "<channel|>"] or ids[-1] != tok.convert_tokens_to_ids(TURN_END):
            bad += 1
    ids, off = ds.encode(rows[0])
    print(f"문항 {len(rows)}개 · 토큰 길이 최소 {min(lens)} · 최대 {max(lens)} (max_seq {args.max_seq})")
    print("맨 앞:", tok.convert_ids_to_tokens(ids[:4]))
    print("손실 구간 앞:", tok.convert_ids_to_tokens(ids[off - 3:off + 4]))
    print("손실 구간 끝:", tok.convert_ids_to_tokens(ids[-3:]))
    print("모양이 다른 문항:", bad)
    if bad or max(lens) > args.max_seq:
        sys.exit(1)


def _last_checkpoint(run: Path) -> tuple[int, Path]:
    """학습 폴더(이어 한 하위 폴더 포함)에서 가장 많이 학습한 체크포인트. 하위 폴더의 번호는 이어 한 자리부터 센다."""
    best = (0, None)
    for f in run.glob("*_adapters.safetensors"):
        best = max(best, (int(f.name.split("_")[0]), f), key=lambda x: x[0])
    for sub in run.glob("resume-*"):
        base = int(sub.name.split("-")[1])
        for f in sub.glob("*_adapters.safetensors"):
            best = max(best, (base + int(f.name.split("_")[0]), f), key=lambda x: x[0])
    if best[1] is None:
        sys.exit(f"체크포인트가 없습니다: {run}")
    return best


def cmd_train(args) -> None:
    import mlx.optimizers as optim
    from mlx_lm import load
    from mlx_lm.tuner.datasets import CacheDataset
    from mlx_lm.tuner.trainer import TrainingArgs, train
    from mlx_lm.tuner.utils import linear_to_lora_layers, print_trainable_parameters

    rows = read_jsonl(HERE / "data" / "train_text.jsonl")
    train_rows, valid_rows = split_valid(rows, args.valid_ratio, args.seed)
    if args.resume:
        # 이어 하기 (2026-12-29): 같은 폴더의 마지막 체크포인트(<iter>_adapters.safetensors)부터. 설정·데이터는 처음 것을 그대로 쓴다
        # (다르면 멈춤). Adam의 운동량은 저장되지 않아 처음부터 다시 쌓인다 — 학습률은 멈춘 자리부터 이어 간다
        run = Path(args.resume)
        saved = json.loads((run / "train_config.json").read_text())
        if saved["valid_ids"] != [r["id"] for r in valid_rows] or saved["train"] != len(train_rows):
            sys.exit("데이터가 처음 학습 때와 다릅니다 (train_text.jsonl을 다시 만들었나요?) — 이어 할 수 없음")
        for k in ("rank", "dropout"):
            setattr(args, k, saved["lora"][k])
        args.alpha, args.num_layers, args.lr = saved["lora"]["scale"] * saved["lora"]["rank"], saved["num_layers"], saved["lr"]
        args.epochs, args.batch, args.grad_accum, args.max_seq, args.model = (
            saved["epochs"], saved["batch"], saved["grad_accum"], saved["max_seq"], saved["base"])
        done, last = _last_checkpoint(run)
        out = run / f"resume-{done:07d}"
        out.mkdir(exist_ok=True)
    else:
        done, last = 0, None
        out = Path(args.out or HERE / "runs" / datetime.now().strftime("%Y%m%d-%H%M"))
        out.mkdir(parents=True, exist_ok=True)

    model, tok = load(args.model)
    model.freeze()
    lora = {"rank": args.rank, "scale": args.alpha / args.rank, "dropout": args.dropout}
    linear_to_lora_layers(model, args.num_layers, lora)
    if last:
        model.load_weights(str(last), strict=False)
        print(f"이어 하기: {last.name} ({done}번째까지 학습함) → 결과는 {out}")
    print_trainable_parameters(model)

    total = math.ceil(len(train_rows) * args.epochs / args.batch)
    iters = total - done
    if iters <= 0:
        sys.exit(f"이미 끝까지 학습함 ({done}/{total})")
    updates = max(1, total // args.grad_accum)
    warmup = max(1, round(updates * 0.05))
    schedule = optim.join_schedules(
        [optim.linear_schedule(0.0, args.lr, warmup), optim.cosine_decay(args.lr, updates - warmup, args.lr * 0.1)],
        [warmup],
    )
    skip = done // args.grad_accum
    lr = (lambda step: schedule(step + skip)) if skip else schedule
    config = {
        "base": args.model, "lora": lora, "num_layers": args.num_layers, "lr": args.lr, "warmup_updates": warmup,
        "updates": updates, "iters": total, "resumed_from": done, "epochs": args.epochs, "batch": args.batch, "grad_accum": args.grad_accum,
        "max_seq": args.max_seq, "seed": args.seed, "train": len(train_rows), "valid": len(valid_rows),
        "valid_ids": [r["id"] for r in valid_rows], "format": "raw [<bos>]+prompt+completion, loss on completion",
    }
    (out / "train_config.json").write_text(json.dumps(config, ensure_ascii=False, indent=2))
    print(json.dumps({k: v for k, v in config.items() if k != "valid_ids"}, ensure_ascii=False))
    print(f"학습률 최대값 {args.lr} (워밍업 {warmup} · 전체 업데이트 {updates}) — 아래 로그의 learning_rate가 이 값까지 가는지 볼 것")

    # mlx_lm.load(adapter_path=…)가 읽는 설정. 학습 전에 써 둬야 중간에 멈춘 체크포인트도 eval --adapter로 잴 수 있다
    (out / "adapter_config.json").write_text(json.dumps({
        "fine_tune_type": "lora", "num_layers": args.num_layers, "lora_parameters": lora, "model": args.model,
    }, indent=2))
    train(
        model,
        optim.AdamW(learning_rate=lr, weight_decay=0.0),
        CacheDataset(RawCompletions(train_rows, tok)),
        CacheDataset(RawCompletions(valid_rows, tok)),
        args=TrainingArgs(
            batch_size=args.batch, iters=iters, val_batches=-1, steps_per_report=10,
            steps_per_eval=args.eval_every, steps_per_save=args.save_every, adapter_file=str(out / "adapters.safetensors"),
            max_seq_length=args.max_seq, grad_checkpoint=True, grad_accumulation_steps=args.grad_accum,
        ),
    )
    print(f"끝 → {out}")


def first_json(text: str) -> dict | None:
    """맨 앞 JSON 하나만 읽고 스키마 칸(kind·keywords·form·drug_type)만 남긴다.

    llama.cpp는 JSON 스키마 문법으로 칸 이름·닫기를 강제하지만 MLX에는 그게 없어, 베이스가 스키마에 없는 칸
    ('side_effect': '졸음', 'emergency': False)을 덧붙이거나 닫은 뒤 다른 글을 이어 썼음(2026-12-28 실측).
    없는 칸은 앱이 쓰지 않으므로 버린다. 칸 값이 글자가 아니면(False 등) 빈칸으로 본다.
    """
    try:
        obj, _ = json.JSONDecoder().raw_decode(text[text.index("{"):])
    except ValueError:
        return None
    if not isinstance(obj, dict):
        return None
    return {k: obj[k] if isinstance(obj.get(k), str) else "" for k in ("kind", "keywords", "form", "drug_type")}


def cmd_eval(args) -> None:
    from mlx_lm import load, stream_generate
    from mlx_lm.sample_utils import make_sampler

    from eval_plan import ROOT as R, load_rows, report, rule_emergency

    model, tok = load(args.model, adapter_path=args.adapter) if args.adapter else load(args.model)
    texts = {r["id"]: r for r in read_jsonl(HERE / "data" / f"{args.split}_text.jsonl")}
    rows = [r for r in load_rows(args.split) if r["id"] in texts]
    greedy, end_id = make_sampler(temp=0.0), tok.convert_tokens_to_ids(TURN_END)
    results = []
    for i, row in enumerate(rows, 1):
        t0 = time.time()
        ids = [BOS_ID] + tok.encode(texts[row["id"]]["prompt"] + THINK_PREFIX + JSON_HEAD, add_special_tokens=False)
        text, raw = JSON_HEAD, None
        for resp in stream_generate(model, tok, ids, max_tokens=160, sampler=greedy):
            if resp.token == end_id:
                break
            text += resp.text
            if "}" in resp.text:  # 첫 JSON이 닫히면 멈춤 (베이스는 닫은 뒤 <channel|>·생각 글을 더 씀)
                raw = first_json(text)
                if raw is not None:
                    break
        if raw is None:
            raw = first_json(text)
        if raw is None:
            raw = {"error": "JSON 아님", "text": text[:120]}
        sec = time.time() - t0
        results.append((row, raw, sec))
        print(f"[{i}/{len(rows)}] {sec:4.1f}s {'규칙' if rule_emergency(row) else ''} {row['q']} → {raw}")
    name = Path(args.adapter).name if args.adapter else "base"
    out = R / "eval-results" / f"plan-mlx-{name}-{datetime.now():%Y%m%d-%H%M}.md"
    title = (f"MLX · 모델 `{args.model}` · 어댑터 `{args.adapter or '없음'}` · 생각 0과 같은 앞머리 · greedy · "
             f"문항 {len(results)}개 ({args.split}) · 문항당 평균 {sum(r[2] for r in results) / len(results):.1f}초 "
             "(llama.cpp 서빙과 조건이 다른 1차 점수)")
    print(f"앱 결과 같음 {report([results], title, out):.0f}% → {out}")


def main() -> None:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("check", "train", "eval"):
        p = sub.add_parser(name)
        p.add_argument("--model", default=BASE, help="MLX 베이스 (HF 이름 또는 로컬 폴더)")
        p.add_argument("--max-seq", type=int, default=1280)
    t = sub.choices["train"]
    t.add_argument("--out", help="결과 폴더 (기본 runs/<날짜>)")
    t.add_argument("--resume", help="멈춘 학습 폴더(runs/<날짜>) — 마지막 체크포인트부터 이어 함, 결과는 그 안 resume-<번째>/")
    t.add_argument("--rank", type=int, default=16)
    t.add_argument("--alpha", type=float, default=16.0, help="scale = alpha / rank (Unsloth·PEFT와 같은 뜻)")
    t.add_argument("--dropout", type=float, default=0.0)
    t.add_argument("--num-layers", type=int, default=-1, help="LoRA를 붙일 층 수 (뒤에서부터, -1이면 전부 42층)")
    t.add_argument("--lr", type=float, default=1e-4)
    t.add_argument("--epochs", type=float, default=2.0)
    t.add_argument("--batch", type=int, default=1)
    t.add_argument("--grad-accum", type=int, default=8)
    t.add_argument("--valid-ratio", type=float, default=0.1)
    t.add_argument("--eval-every", type=int, default=100, help="검증 손실 간격 (iters, 한 번에 검증 54문항 약 7분)")
    t.add_argument("--save-every", type=int, default=50, help="어댑터 저장 간격 (iters, 저장은 몇 초) — runs/<날짜>/<iter>_adapters.safetensors")
    t.add_argument("--seed", type=int, default=0)
    e = sub.choices["eval"]
    e.add_argument("--adapter", help="학습 결과 폴더 (없으면 베이스)")
    e.add_argument("--split", default="eval")
    args = ap.parse_args()
    {"check": cmd_check, "train": cmd_train, "eval": cmd_eval}[args.cmd](args)


if __name__ == "__main__":
    main()
