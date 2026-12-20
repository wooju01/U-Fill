#!/usr/bin/env python3
"""medgemma2 E4B judge QLoRA — Unsloth Core(CUDA) 참고 스크립트.

실행하지 마라. 확정 경로는 맥북 Unsloth Studio(MLX)이고, 코랩은 쓰지 않는다
(2026-12-22 결정). 이 파일은 하이퍼파라미터 기본값(r=16, lr=1e-4,
파일럿 3 epoch, max_seq 1024)의 근거로만 남겨 둔 것이다.
Unsloth Core(pip)는 CUDA 전용이라 맥에서 안 돌고, RTX 3070 Ti 8GB는
E4B QLoRA 기준 약 10GB에 못 미친다.
"""
import argparse, json
from pathlib import Path

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default="unsloth/medgemma-2-E4B-it",
                    help="없으면 google/medgemma-2-E4B-it (HF 토큰 필요)")
    ap.add_argument("--data", default="data/pilot")
    ap.add_argument("--out", default="outputs/pilot")
    ap.add_argument("--epochs", type=float, default=3.0)
    ap.add_argument("--lr", type=float, default=1e-4)
    ap.add_argument("--r", type=int, default=16)
    ap.add_argument("--max-seq", type=int, default=1024)
    ap.add_argument("--gguf", action="store_true", help="학습 후 q4_k_m GGUF까지 내보내기")
    args = ap.parse_args()

    from unsloth import FastModel
    from unsloth.chat_templates import get_chat_template, train_on_responses_only
    from datasets import Dataset
    from trl import SFTTrainer, SFTConfig

    model, tokenizer = FastModel.from_pretrained(
        model_name=args.model,
        dtype=None,                 # T4는 fp16 자동 선택
        max_seq_length=args.max_seq,
        load_in_4bit=True,          # QLoRA
        full_finetuning=False,
    )
    # 작은 모델은 non-thinking 템플릿 (judge는 thinking 없이 JSON만 뱉어야 한다)
    tokenizer = get_chat_template(tokenizer, chat_template="gemma-4")

    model = FastModel.get_peft_model(
        model,
        finetune_vision_layers=False,   # 텍스트 judge만 학습
        finetune_language_layers=True,
        finetune_attention_modules=True,
        finetune_mlp_modules=True,
        r=args.r,
        lora_alpha=args.r,
        lora_dropout=0,
        bias="none",
        random_state=3407,
    )

    def load(split):
        rows = [json.loads(l) for l in
                (Path(args.data) / f"{split}.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
        def fmt(ex):
            text = tokenizer.apply_chat_template(
                ex["messages"], tokenize=False, add_generation_prompt=False)
            return {"text": text.removeprefix("<bos>")}
        return Dataset.from_list(rows).map(fmt, remove_columns=["messages"])

    train_ds, valid_ds = load("train"), load("valid")
    print(f"train {len(train_ds)} / valid {len(valid_ds)}")

    trainer = SFTTrainer(
        model=model,
        tokenizer=tokenizer,
        train_dataset=train_ds,
        eval_dataset=valid_ds,
        args=SFTConfig(
            dataset_text_field="text",
            per_device_train_batch_size=1,      # T4 16GB 기준
            gradient_accumulation_steps=8,
            warmup_ratio=0.03,
            num_train_epochs=args.epochs,
            learning_rate=args.lr,
            logging_steps=10,
            eval_strategy="epoch",
            save_strategy="epoch",
            optim="adamw_8bit",
            weight_decay=0.001,
            lr_scheduler_type="cosine",
            seed=3407,
            output_dir=args.out,
            report_to="none",
        ),
    )
    # 답(JSON)에만 loss — 프롬프트 암기 방지
    trainer = train_on_responses_only(
        trainer,
        instruction_part="<|turn>user\n",
        response_part="<|turn>model\n",
    )
    trainer.train()

    adapter_dir = f"{args.out}/adapter"
    model.save_pretrained(adapter_dir)
    tokenizer.save_pretrained(adapter_dir)
    print(f"adapter saved: {adapter_dir}")

    if args.gguf:
        # 주의: 병합 GGUF에서 비전 타워/PLE가 살아남는지, mmproj 없이
        # 라우터에 붙는지 반드시 별도 검증할 것 (README 게이트 참조)
        model.save_pretrained_gguf(f"{args.out}/gguf", tokenizer,
                                   quantization_method="q4_k_m")
        print(f"gguf saved: {args.out}/gguf")

if __name__ == "__main__":
    main()
