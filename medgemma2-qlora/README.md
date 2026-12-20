# medgemma2 E4B judge QLoRA (Unsloth 기준)

목표: medgemma2 judge의 형식 오류(thinking이 토큰 예산을 먹어 빈 응답)와
응급 판정 일반화를 고친다. answer 학습은 judge 검증 뒤 2단계.

## 플랫폼 판정 (Unsloth 기준)

- **RTX 3070 Ti 8GB: 불가.** QLoRA 10GB에 못 미친다. 추론 전용.
- **맥북 M1 Max 32GB: Unsloth Studio(MLX)로 학습 가능** (공식 요구사항 문서 기준
  Mac training·MLX·GGUF inference 전부 지원, 2026-12-22 확인).
  단 Unsloth Core(pip)는 여전히 CUDA 전용이라 `train_unsloth.py`는 맥에서 안 돈다.
  맥에서는 Studio UI로 학습하고, 데이터셋(jsonl)은 그대로 재사용한다.
  베이스 모델은 `Xylolabs/medgemma-2-E4B-it-MLX-8bit`로 확정 (2026-12-22 사용자 결정).

## 데이터

`generate_dataset.py` — 라벨은 템플릿 규칙이 결정, 운영 judge 프롬프트
(common.py + models.jsonc medgemma2 override: 증상만 있으면 drugs)를 그대로 렌더링.
기존 평가셋 200건과 exact/near-duplicate 제거, valid는 표면 변형 그룹 단위 분리.

실측 생성 결과 (2026-12-22, 평가셋 4파일 제외 적용):

- pilot 1,000건: train 868 / valid 132 (전 카테고리 목표 충족)
- full 목표 4,000건: **3,530건 생성** (train 3,050 / valid 480).
  emergency 1,200·drugs 1,400은 충족, general 207/480·refuse 227/320·rewrite 56/160은
  템플릿 풀 부족으로 미달. 이 셋은 모델 paraphrase 증강이 필요하고,
  표면 변형(접두사)만으로는 의미 다양성이 안 늘어난다.

재생성:

```bash
python3 generate_dataset.py --n 1000 --out data/pilot \
  --exclude ~/수업/U-Fill/backend-shadow/answer-eval/compare-v2-20261218/cases-v2-100.json \
  --exclude ~/수업/U-Fill/backend-shadow/answer-eval/cases-answer.json \
  --exclude ~/수업/U-Fill/backend-shadow/scripts/cases.json \
  --exclude ~/수업/U-Fill/scripts/chat_eval_cases.json
```

## 학습 (맥북 Unsloth Studio)

```bash
curl -fsSL https://unsloth.ai/install.sh | sh
unsloth studio -p 8888   # http://localhost:8888
```

Studio Training 탭에서 medgemma-2-E4B MLX 모델과 `data/pilot/train.jsonl`을 골라 학습한다.
파일럿 전에 더미 20건 스모크 테스트(학습 몇 스텝 → 어댑터 저장 → GGUF export →
llama-server 기동)를 먼저 통과할 것. 자세한 순서는 `INSTRUCTION.md` 참조.
`train_unsloth.py`는 CUDA 환경용 참고 스크립트라 맥에서는 안 돈다.

학습 파일은 `data/pilot/train.jsonl` 868건만 쓴다. valid 132건은 게이트 측정
전용이라 Studio에 올리지 않는다.
설정 근거: r=16, lr=1e-4, 파일럿 3 epoch, batch 1×grad-accum 8, max_seq 1024,
non-thinking `gemma-4` 템플릿, 답(JSON)에만 loss(train_on_responses_only),
비전 타워 동결. E4B loss 13~15는 멀티모달 모델 특성상 정상 범위라는 게 Unsloth 가이드 설명.

## 게이트 (순서대로, 하나라도 실패하면 다음으로 안 감)

1. 파일럿 어댑터로 valid 132건 추론: JSON 파싱 실패 0건, 빈 응답 0건인가.
2. 응급 recall: valid 응급 케이스 놓침 0건인가. 오탐(fp)도 같이 본다.
3. 기존 평가셋(v2 100·답변 60·behavior)은 학습에 안 넣었으므로 회귀 확인용으로만 측정.
   점수가 올라도 그걸 성능 주장 근거로 쓰지 않는다. 새 held-out으로 따로 잰다.
4. GGUF 병합(`--gguf`) 후 비전 타워/PLE 유지와 라우터(mmproj 없음) 기동을 확인하고,
   기존 Q4_K_M 베이스라인과 같은 조건(temperature·프롬프트·오버라이드)으로 재측정.

## 남은 일

- general/refuse/rewrite paraphrase 증강 (모델 표현 변형, 라벨은 규칙 유지)
- 생성 데이터 100~200건 샘플 사람 검수
- answer SFT는 judge 게이트 통과 후 별도 데이터로
