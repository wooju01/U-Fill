# 질문 정리 파인튜닝 (MedGemma 2 E4B, LoRA)

채팅의 '질문 정리'(증상 도구 C 방식의 첫 단계, `backend/app/prompts/symptom_search.py`의 `REWRITE`)만 학습한다.
질문 하나 → JSON `{kind, keywords, form, drug_type}`. 약 지식은 가르치지 않는다 (지식은 식약처 설명서 카드가 준다).

## 왜

측정에서 깎인 점수 중 질문 정리에서 시작한 것: 칸이 뒤바뀜(찾을 말 '통증'·약 종류 '진통제'), '그중에…'를 앞 답 비교(previous)로 못 봄,
사용자 말을 설명서 말로 못 바꿈('명치 쓰림' → 속쓰림). 지금은 JSON 전에 128토큰 생각을 시켜서 고치는데 질문마다 몇 초가 더 든다.
학습한 모델이 생각 없이(0) 같은 정확도를 내면 정확도와 속도가 함께 좋아진다.

## 파일

| 파일 | 내용 |
|---|---|
| `data/seed.jsonl` | 정답 데이터 (사람이 고치는 곳). 한 줄에 `id·split(train/eval)·prev(앞 질문, 있으면)·q·kind·keywords·form·drug_type` |
| `build.py` | seed → `data/train_text.jsonl`·`data/eval_text.jsonl` (prompt·completion을 llama 서버가 실제로 만드는 글자 그대로, 아래 '학습 글 모양'). `--check`로 서버와 글자 비교 |
| `eval_plan.py` | 평가 문항을 llama 서버 모델에 앱과 같은 호출로 묻고 '앱 결과 같음'(앱이 실제로 쓰는 값으로 비교)·칸별 정확도·속도 → `eval-results/plan-*.md`. `--repeat 3`(반복 평균), `--rescore`(모델 없이 다시 채점) |
| `train_mlx.py` | 맥(MLX) LoRA 학습·1차 평가, 베이스 Xylolabs MLX 4bit(8bit는 16GB 맥에서 빠듯). `check`(토큰 모양) · `train` · `eval [--adapter]` — 사용법은 파일 머리말 |
| `to_gguf.py` | 학습한 MLX 어댑터 → PEFT → llama.cpp LoRA GGUF + 델타 확인 (llama 서버와 같은 commit의 llama.cpp 소스 필요, 사용법은 파일 머리말) |
| `audit_seed.py` | seed를 라벨 규칙·앱이 쓰는 방식으로 훑어 걸린 줄만 보고서로 (`python3 finetune/question_plan/audit_seed.py`) |

평가 문항(split=eval, 40개)은 학습에 쓰지 않는다. 시험 문항(split=test, 42개, 2026-12-29)은 v3 보강 데이터가 평가 문장에서 약 이름만 바꾼 꼴이 많아(닮은 정도 0.8~0.89) 평가 점수를 믿기 어려워 새로 썼다 — 줄임말·오타·띄어쓰기 없음·'거기서·위에 거' 같은 말투, 학습·평가 문장과 닮은 정도 0.78 이하. 학습 데이터를 이 문항에 맞춰 고치지 않는다. 채팅 측정 세트(`scripts/chat_eval_cases_app10c.json`)의 12문항이 들어 있다.

## 무엇을 학습하나

- **학습하는 것**: 질문 하나(+앞 질문) → 질문 정리 JSON `{kind, keywords, form, drug_type}` 하나. 답은 생각 예산 0일 때 서버가 내는 모양. 지시문은 2026-12-30부터 **짧은 `REWRITE_SHORT`**(195토큰)가 기본 — 긴 `REWRITE`(916토큰)의 예시·말 바꾸기·규칙은 seed의 문장 짝으로 배운다. `build.py --prompt long`이면 예전처럼 긴 지시문(1922·1111 어댑터가 이것으로 학습함). 평가는 학습한 지시문과 같게: `eval_plan.py --prompt short|long`(기본 long = 지금 앱). 앱은 어댑터 스위치를 켤 때만 짧은 지시문을 보내야 한다(아직 연결 전).
- **학습하지 않는 것**: 답 쓰기·계획·약 지식. 답은 베이스 MedGemma 2가 그대로 쓴다(동료분 실험: 답까지 학습하면 46문항 38 → 26~28).
- **어떻게**: LoRA(rank 16, alpha 16, 42층 전부, 학습률 최대 1e-4 + 워밍업 5% + 코사인, 2 epoch, batch 1 × 누적 8, 답에만 손실). 학습 데이터의 10%는 검증 손실용, 평가 문항은 끝 점수에만.
- **목표**: 생각 0에서 지금 생각 128보다 '앱 결과 같음'이 높고, 응급 놓침 0. 특히 previous(그중 + 사람·부작용), 주의·병용의 찾을 말 채우기, 부작용/증상 구분, 음식·일상 구분.

## 비교할 것 (같은 평가 66문항, 각 3회)

| 조건 | 어디서 | 명령 |
|---|---|---|
| A. 베이스 · 생각 128 (지금 앱) | llama.cpp Q4_K_M | `eval_plan.py --think 128` — 69%, 11.8초 (2026-12-28) |
| B. 베이스 · 생각 0 | llama.cpp Q4_K_M | `eval_plan.py --think 0` — 63%, 3.3초 (2026-12-28) |
| C. 베이스 · MLX 1차 | MLX 4bit | `train_mlx.py eval` |
| D. 어댑터 · MLX 1차 | MLX 4bit | `train_mlx.py eval --adapter runs/<날짜>` |
| E. 어댑터 · 생각 0 (서빙 조건) | llama.cpp | GGUF로 바꾼 뒤 `eval_plan.py --model <어댑터 모델> --think 0 --repeat 3` |

- C·D는 같은 조건끼리만 비교(학습이 됐는지). 서빙 품질은 E와 A·B로 판단 — 동료분 보고서 10번(평가기와 서빙 조건 차이).
- E 전에 어댑터가 실제로 적용됐는지: scale 0은 베이스와 글자가 같고 scale 1은 달라야 한다(보고서 6번). GPU로 도는지도 먼저 본다(7번).
- 답 쓰기 회귀: 어댑터를 질문 정리 호출에만 붙이므로 원칙상 영향이 없지만, 붙이는 방식에 따라 `scripts/chat_eval.py`로 한 번 확인한다.
- 판정: 1~2문항 차이는 노이즈 — 3회 평균으로 본다(보고서 13번).

## 학습 글 모양 (2026-12-28 실측 — 꼭 지킬 것)

동료분 파인튜닝에서 생각 트리거·채널 닫기가 학습·서빙에서 달라 빈 응답이 쏟아졌다. 그래서 학습 도구의 채팅 템플릿을 쓰지 않고
서버가 실제로 만드는 글자로 학습한다.

- 앱의 질문 정리 호출은 생각 0이든 128이든 `enable_thinking: True`를 보낸다 → 시스템 턴 맨 앞에 `<|think|>`가 들어간다.
- 생각 예산 0이면 서버가 실제로 내는 답: `<|channel>thought<channel|>{ JSON(들여쓰기 2칸) }`. 학습 답도 이 글자 그대로 + `<turn|>`.
  채팅 템플릿으로 답을 그리면 `<|channel>thought\n<channel|>`(줄바꿈)이라 한 글자 다르다.
- 서빙에서도 생각 예산 0(`thinking_budget_tokens: 0`)을 그대로 보낸다 — 모델이 닫기를 못 배워도 서버가 채널을 닫아 준다.
- 학습 설정: prompt-completion 형식, 채팅 템플릿 적용 끔, completion에만 손실. BOS가 두 번 붙지 않는지 확인.
- 학습 전 `build.py --check`로 지금 서버 템플릿과 글자가 같은지 본다(모델 파일·llama.cpp를 바꾸면 다시).

## 라벨 규칙 (REWRITE를 따름)

- **keywords**: 설명서에 쓰는 말 1~3개, 쉼표로. 증상은 '그 약이 무엇에 쓰이는지'(졸린 약 → 불면, 잠 깨는 약 → 졸음).
  부작용은 물은 부작용, 특정 부작용 없이 통째로 물으면 빈칸. 주의는 사람·병(임부·수유부·어린이·고령자·고혈압). 병용은 같이 먹는 약·술.
  food·emergency·previous·drug·none은 빈칸.
- **form**: 사용자가 바르는 약을 찾을 때만 `바르는`(발라·바를·연고·크림), 아이 약을 찾는 증상 질문이면 `어린이`. 주의 질문의 '어린이'는 keywords에.
- **drug_type**: 제품 대신 약 종류를 말했을 때만 그 종류가 쓰이는 말(콧물약 → 콧물, 감기약 → 감기, 수면제 → 불면, 진통제 → 통증, 위장약 → 속쓰림).
- 제품 이름 하나를 묻는 질문은 drug, 제품 + 술·다른 약은 interaction.

## 순서

1. **데이터 검수·늘리기** — 지금 671개(학습 605·평가 66). 첫 232개 + v2 376개(2026-12-28, `src: v2-20261228`, 약한 유형 위주) + v3 63개(같은 날, `src: v3-20261228`, 약 종류 + 부작용·주의·병용 — 첫 학습이 약 종류 칸을 비움). 실제 채팅에서 틀린 질문을 더한다.
   양을 늘리는 것보다 헷갈리는 짝(응급/부작용 질문, 일상/증상, 그중/새 질문)을 늘린다 — 동료분 실험에서 4,000개가 1,000개보다 나빴음.
2. **학습 전 점수** — 백엔드·llama 서버를 켜고
   `cd backend && uv run python ../finetune/question_plan/eval_plan.py` (생각 128, 앱과 같음)
   `cd backend && uv run python ../finetune/question_plan/eval_plan.py --think 0` (생각 없이)
3. **데이터 만들기** — `cd backend && uv run python ../finetune/question_plan/build.py --check` 뒤 `build.py`
4. **LoRA 학습** — 맥: `train_mlx.py check` → `train` → `eval --adapter`. (CUDA라면 같은 prompt·completion으로 TRL을 써도 됨.) 값은 '무엇을 학습하나'. 스크립트 인자로 고정하고 시작 직후 로그의 learning_rate를 확인. mlx-lm 0.32.2는 Gemma 4(`gemma4`)를 지원한다(확인함).
5. **GGUF로 바꾸기** — D가 C보다 나을 때만. 두 길 중 하나 (스크립트는 학습 결과를 보고 만든다):
   - LoRA GGUF(`convert_lora_to_gguf.py`): MLX 어댑터를 PEFT 모양으로 바꿔야 함(동료분이 만든 변환 경로가 있음 — 먼저 받아 쓰기). 한 서버에 `--lora`로 올려 질문 정리 요청에만 scale 1을 주면 모델 바꿔 올리기가 없다.
   - 합친 모델: `mlx_lm.fuse --dequantize` → `convert_hf_to_gguf.py` → `llama-quantize Q4_K_M`. 변환은 쉽지만 따로 된 모델이라 질문 정리 때마다 모델을 바꿔 올린다.
6. **앱에 붙이기** — 시험용 묶음을 더하고(models.jsonc는 팀원과 먼저 맞추기) 표의 E를 잰다. 어댑터는 질문 정리 호출에만 — 답 쓰기에는 붙이지 않는다.

## 주의

- 학습 데이터에 실제 사용자 질문을 넣을 때는 이름·날짜 등 개인정보를 지우고, 건강정보 동의 범위 안에서만.
- MedGemma 약관(Health AI Developer Foundations)은 파인튜닝을 허용한다. 학습한 모델을 밖에 올리기 전에는 다시 확인.


## 시험 문항 결과 (2026-12-29, split=test 42개, 응급 규칙이 잡는 2개 뺀 40개)

| 조건 | 앱 결과 같음 | 문항당 |
|---|---|---|
| 지금 앱 (Q4_K_M, 생각 128) | 68% | 8.5초 |
| Q4_K_M, 생각 0 | 57% | 2.3초 |
| MLX 4bit, 학습 전 | 60% | 4.6초 |
| MLX 4bit + 어댑터 (runs/20261228-1922) | 100% | 4.6초 |
| **Q4_K_M + 어댑터 GGUF, 생각 0** | **100%** | **2.6초** |

E 재기: 어댑터를 붙인 단독 서버를 띄우고 `eval_plan.py --split test --think 0 --server http://127.0.0.1:8090/v1`
(`llama-server -m <Q4_K_M> --lora <question-plan-lora-final.gguf> -c 8192 --jinja --reasoning off -ngl 999 --port 8090`).

## 팀원이 어댑터 쓰는 법 (시험, 기본은 꺼짐)

어댑터 파일(`question-plan-lora-final.gguf`, 약 77MB)은 저장소에 넣지 않는다(`runs/`는 git 제외). 팀 공유 드라이브에서 받는다 —
MedGemma 약관(Health AI Developer Foundations)을 따르므로 팀 안에서만 나눈다. 파일 이름에 학습 날짜(`20261228-1922`)가 있는 것을 받는다.

1. **받기**: 받은 파일을 아무 폴더에 둔다. 저장소 안이면 `finetune/question_plan/runs/` 아래(git에 안 올라감).
2. **llama 서버에 붙이기**: 저장소 맨 위 `models.local.jsonc`(각자 PC 전용, git 제외)의 `medgemma2`에 경로를 넣는다.
   ```jsonc
   {
     "models": {
       "medgemma2": { "server": { "options": {
         "lora": "<받은 파일의 절대 경로>",        // Windows도 / 로 적어도 됨: C:/Users/.../question-plan-lora-final.gguf
         "lora-init-without-apply": true
       } } }
     }
   }
   ```
   이미 `models.local.jsonc`가 있으면(`n-gpu-layers` 자동 맞춤 값 등) 그 파일의 `medgemma2` 묶음 안에 두 줄만 더한다.
3. **앱 스위치 켜기**: `backend/.env`에 `QUESTION_PLAN_LORA=true`.
4. **다시 켜기**: `cd backend && uv run python -m app.core.llm_server stop` 뒤 백엔드를 다시 켠다(켜질 때 `scripts/llm-models.ini`를 새로 만들고 llama 서버를 띄움).
5. **확인**: `curl -s http://127.0.0.1:8080/models`에서 `medgemma2`의 args에 `--lora`가 보이면 붙은 것.

주의:
- **어댑터는 `ggml-org/medgemma-2-E4B-it-GGUF:Q4_K_M`(앱 기본 medgemma2)에만 붙인다.** 다른 양자화·모델에 붙이면 안 된다. CPU로 돌려도 이 짝만 같으면 된다.
- **2·3은 같이 켜고 같이 끈다.** 라우터 프리셋의 `lora-init-without-apply`는 먹지 않아서(2026-12-29 실측), 서버에 어댑터가 올라가 있으면
  앱이 scale을 적지 않은 요청에도 어댑터가 켜진다. 스위치(3)가 켜져 있어야 앱이 질문 정리 밖의 요청에 scale 0을 보낸다.
  어댑터를 끄려면 `.env`를 `false`로 바꾸고 `models.local.jsonc`의 두 줄도 지운 뒤 4번처럼 다시 켠다.
- `scripts/llm-models.ini`에 내 PC 경로가 들어가므로 이 파일은 커밋하지 않는다.
- 아직 약점이 있다(사람 + 음식 질문을 약 질문으로 봄, '먹는 약 말고 붙이는 걸로' 같은 이어지는 질문에서 앞 증상을 놓침). 다시 학습한 뒤 팀 기본값으로 바꿀지 정한다.
