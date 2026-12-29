"""MLX LoRA 어댑터 → PEFT → llama.cpp LoRA GGUF (앱의 Q4_K_M에 질문 정리 호출에만 붙일 파일).

    cd <저장소 맨 위>
    uv run --no-project --with torch --with safetensors --with numpy --with transformers --with sentencepiece \
        --with protobuf python finetune/question_plan/to_gguf.py finetune/question_plan/runs/20261228-1922 \
        --llama-src <llama.cpp 소스 폴더>

순서 (동료분 medgemma2-qlora/peft_convert.py와 같은 방식):
1. 이름 바꾸기: MLX `language_model.model.layers.N.X.lora_a/b` → PEFT `base_model.model.model.layers.N.X.lora_A/B.weight`
   (llama.cpp tensor_mapping의 Gemma 이름이 `model.layers.{bid}.…`)
2. 전치: MLX lora_a (in, r)·lora_b (r, out) → PEFT lora_A (r, in)·lora_B (out, r). 값은 그대로.
   MLX는 y += scale · (x @ a) @ b 이고 PEFT는 y += (alpha / r) · B @ A @ x 라서 alpha = scale · r.
3. config-only 변환: 베이스 가중치는 읽지 않고 MLX 베이스의 config.json(양자화 칸은 뺌)만 `--base`로 준다.
   변환기는 llama 서버와 같은 버전이어야 한다 (llama-server --version의 commit, 예: 1579b0254 —
   unsloth에 든 llama.cpp는 Gemma 4를 모름). 받기: https://codeload.github.com/ggml-org/llama.cpp/tar.gz/<commit>
4. 확인: GGUF의 텐서 수가 MLX와 같고, 몇 개 층의 B@A가 MLX의 (a@b)ᵀ와 같은지.

결과: <run>/question-plan-lora-<체크포인트>.gguf. 서버에서는 --lora로 올리되 꺼 두고(--lora-init-without-apply)
질문 정리 요청에만 "lora": [{"id": 0, "scale": 1}]로 켠다 (답 쓰기는 베이스 그대로).
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

import numpy as np
from safetensors.numpy import load_file, save_file

MLX_BASE = "Xylolabs/medgemma-2-E4B-it-MLX-4bit"
HF_BASE = "google/medgemma-2-E4B-it"


def mlx_base_config() -> Path:
    from huggingface_hub import snapshot_download

    return Path(snapshot_download(MLX_BASE, allow_patterns=["config.json"])) / "config.json"


def to_peft(run: Path, ckpt: str, out: Path) -> tuple[dict, dict]:
    """MLX 어댑터 → PEFT 폴더. (MLX 텐서, PEFT 텐서)를 돌려준다."""
    cfg = json.loads((run / "adapter_config.json").read_text())
    lp = cfg["lora_parameters"]
    rank, scale = int(lp["rank"]), float(lp["scale"])
    mlx = load_file(str(run / ckpt))
    peft: dict[str, np.ndarray] = {}
    modules: set[str] = set()
    for k, v in mlx.items():
        if not k.startswith("language_model.model.layers.") or not k.endswith((".lora_a", ".lora_b")):
            sys.exit(f"모르는 텐서 이름: {k}")
        path, part = k.rsplit(".", 1)
        hf = "base_model.model.model." + path.removeprefix("language_model.model.")
        name = "lora_A" if part == "lora_a" else "lora_B"
        if v.shape[1 if part == "lora_a" else 0] != rank:
            sys.exit(f"rank가 다름: {k} {v.shape}")
        peft[f"{hf}.{name}.weight"] = np.ascontiguousarray(v.T.astype(np.float32))
        modules.add(path.rsplit(".", 1)[1])
    out.mkdir(parents=True, exist_ok=True)
    save_file(peft, str(out / "adapter_model.safetensors"))
    (out / "adapter_config.json").write_text(json.dumps({
        "peft_type": "LORA", "task_type": "CAUSAL_LM", "r": rank, "lora_alpha": scale * rank,
        "lora_dropout": 0.0, "bias": "none", "fan_in_fan_out": False,
        "target_modules": sorted(modules), "base_model_name_or_path": HF_BASE,
    }, indent=2))
    # 베이스 설정만 (가중치 없음). MLX의 양자화 칸은 변환기가 읽으면 안 되므로 뺀다.
    base = out / "base"
    base.mkdir(exist_ok=True)
    conf = json.loads(mlx_base_config().read_text())
    for key in ("quantization", "quantization_config"):
        conf.pop(key, None)
    (base / "config.json").write_text(json.dumps(conf, indent=2))
    print(f"PEFT: 텐서 {len(peft)}개 · rank {rank} · alpha {scale * rank} · 모듈 {sorted(modules)}")
    return mlx, peft


def convert(peft_dir: Path, llama_src: Path, outfile: Path) -> None:
    script = llama_src / "convert_lora_to_gguf.py"
    if not script.is_file():
        sys.exit(f"변환기가 없습니다: {script}")
    env = {**os.environ, "PYTHONPATH": f"{llama_src / 'gguf-py'}{os.pathsep}{os.environ.get('PYTHONPATH', '')}"}
    cmd = [sys.executable, str(script), str(peft_dir), "--base", str(peft_dir / "base"),
           "--outtype", "f16", "--outfile", str(outfile)]
    print("실행:", " ".join(cmd))
    subprocess.run(cmd, check=True, env=env)


def verify(mlx: dict, outfile: Path, llama_src: Path) -> None:
    """GGUF의 텐서 수와 몇 개 층의 델타(B@A)를 MLX와 견준다."""
    sys.path.insert(0, str(llama_src / "gguf-py"))
    import gguf

    r = gguf.GGUFReader(str(outfile))
    tensors = {t.name: t for t in r.tensors}
    alpha = next((f.parts[f.data[0]][0] for name, f in r.fields.items() if name.endswith("adapter.lora.alpha")), None)
    print(f"GGUF: 텐서 {len(tensors)}개 (MLX {len(mlx)}개) · alpha {alpha} · {outfile.stat().st_size / 1e6:.1f}MB")
    if len(tensors) != len(mlx):
        sys.exit("텐서 수가 다릅니다 — 변환에서 빠진 층이 있음")
    checks = [("0", "self_attn.q_proj", "attn_q"), ("20", "mlp.down_proj", "ffn_down"),
              ("41", "self_attn.o_proj", "attn_output"), ("5", "per_layer_input_gate", "inp_gate")]
    for bid, mod, gname in checks:
        a = mlx[f"language_model.model.layers.{bid}.{mod}.lora_a"].astype(np.float32)
        b = mlx[f"language_model.model.layers.{bid}.{mod}.lora_b"].astype(np.float32)
        want = (a @ b).T  # (out, in)
        ga = [n for n in tensors if n.startswith(f"blk.{bid}.") and gname in n and n.endswith("lora_a")]
        gb = [n for n in tensors if n.startswith(f"blk.{bid}.") and gname in n and n.endswith("lora_b")]
        if len(ga) != 1 or len(gb) != 1:
            print(f"  확인 못 함: blk.{bid} {gname} (찾은 이름 {ga} {gb})")
            continue
        A = np.array(tensors[ga[0]].data, dtype=np.float32).reshape(list(reversed(tensors[ga[0]].shape.tolist())))
        B = np.array(tensors[gb[0]].data, dtype=np.float32).reshape(list(reversed(tensors[gb[0]].shape.tolist())))
        got = B @ A
        err = float(np.abs(got - want).max() / (np.abs(want).max() + 1e-12))
        print(f"  blk.{bid} {gname}: 모양 {got.shape} · 최대 상대 오차 {err:.2e} {'OK' if err < 1e-2 else '다름!'}")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("run", type=Path, help="학습 결과 폴더 (runs/<날짜>)")
    ap.add_argument("--checkpoint", default="adapters.safetensors", help="예: 0000750_adapters.safetensors")
    ap.add_argument("--llama-src", type=Path, required=True, help="llama 서버와 같은 commit의 llama.cpp 소스 폴더")
    args = ap.parse_args()
    tag = "final" if args.checkpoint == "adapters.safetensors" else args.checkpoint.split("_")[0].lstrip("0")
    peft_dir = args.run / f"peft-{tag}"
    outfile = args.run / f"question-plan-lora-{tag}.gguf"
    mlx, _ = to_peft(args.run, args.checkpoint, peft_dir)
    convert(peft_dir, args.llama_src, outfile)
    verify(mlx, outfile, args.llama_src)
    print(f"끝: {outfile}")


if __name__ == "__main__":
    main()
