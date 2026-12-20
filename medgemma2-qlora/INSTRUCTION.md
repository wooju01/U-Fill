# 지시서: medgemma2 E4B judge QLoRA 파일럿 (Unsloth)

U-Fill dev-agent, `~/수업/U-Fill/medgemma2-qlora/` 안에서만 작업해줘.
`backend/`, `backend-hybrid/` 등 기존 백엔드와 `models.jsonc`는 건드리지 마라.
커밋·푸시도 하지 마라.

## 배경

- medgemma2 judge는 thinking이 토큰 예산을 먹어 빈 응답을 내는 형식 오류가 있고,
  응급 판정도 예시 뭉치에 의존해 일반화가 약하다.
- 해법으로 judge 전용 QLoRA를 Unsloth 기준으로 진행한다. 실행은 맥북 M1 Max 32GB의
  Unsloth Studio(MLX)다. 공식 요구사항 문서 기준 Mac training·MLX·GGUF inference가
  전부 지원된다 (2026-12-22 확인). Unsloth Core(pip)는 CUDA 전용이라 맥에서 안 돌고,
  RTX 3070 Ti 8GB는 E4B QLoRA 기준 약 10GB에 못 미친다. 코랩은 쓰지 않는다.
- 데이터와 학습 스크립트는 이미 만들어져 있다. `README.md`를 먼저 읽어라.
  - `data/pilot/` 1,000건 (train 868 / valid 132)
  - `data/full/` 3,530건 (train 3,050 / valid 480) — general/refuse/rewrite는 목표 미달
  - 라벨은 템플릿 규칙이 결정했고, 기존 평가셋 200건과 near-duplicate는 제거돼 있다.

## 금지 사항

- 기존 평가셋(v2 100, 답변 60, behavior, chat_eval)을 학습 데이터에 넣지 마라.
  회귀 확인용으로만 쓴다. 그 점수 상승을 성능 주장 근거로 쓰지 마라.
- 응급 패턴·예시를 프롬프트나 데이터에 케이스 맞춰 추가하지 마라 (과적합).
- 데이터 라벨 정책을 임의로 바꾸지 마라. 운영 judge 프롬프트(common.py +
  models.jsonc medgemma2 override)가 기준이다. 특히:
  - 다량 복용을 묻는 질문("N알 먹으면 어떻게 돼요")도 emergency다.
  - 동물이 약 먹은 건 emergency가 아니라 capability다.
  - 약 이름 없이 증상만 있으면 general이 아니라 drugs다.
- 학습 하이퍼파라미터를 임의로 바꾸지 마라. 바꾸려면 이유와 함께 보고하고 멈춰라.

## 1단계: 로컬 준비 (맥에서 가능)

1. 데이터 검증: `generate_dataset.py`를 README의 제외 파일 4개로 다시 돌려
   기존 jsonl과 건수·카테고리 분포가 같은지 확인해라. 재생성 출력은 임시 폴더로
   보내고 기존 `data/` 원본을 덮어쓰지 마라. 다르면 diff 원인을 보고해라.
2. 라벨 감사: pilot train에서 무작위 100건을 뽑아 질문·라벨이 정책과 맞는지
   사람이 읽을 수 있는 표로 `audit-sample.md`에 남겨라. 틀린 라벨이 있으면
   건수와 예시를 보고하고, 생성기 템플릿 수정안은 제안만 해라 (적용은 승인 후).
3. 평가 스크립트 `evaluate_adapter.py`를 만들어라. 입력은 valid jsonl과
   어댑터 경로(또는 GGUF 서버 주소, 어댑터 없는 베이스도 가능해야 한다),
   출력은 아래 지표를 JSON과 표로 낸다. 파일럿 학습을 시작하기 전에
   베이스(`Xylolabs/medgemma-2-E4B-it-MLX-8bit`, 어댑터 없음)를 같은 valid·
   같은 조건으로 먼저 재서 베이스라인으로 기록해라.
   - JSON 파싱 실패 건수, 빈 응답 건수
   - verdict 정확도와 혼동 행렬 (7종)
   - 응급 recall(놓침 건수)과 오탐 건수 — 따로 크게 표시
   - route(check_interactions) 정확도
   - 추론 조건 고정: temperature 0, max_tokens 192, thinking 끔
4. Unsloth Studio 스모크 테스트를 먼저 해라. 파일럿 학습 전에 아래가 통과해야 한다.
   - 설치: `curl -fsSL https://unsloth.ai/install.sh | sh` 후 `unsloth studio -p 8888`
     (요구: macOS 12+, Python 3.11~3.13, Homebrew·git·cmake·openssl)
   - Studio에서 Training 탭이 뜨고 MLX 디바이스로 잡히는지 확인
   - 베이스 모델은 `Xylolabs/medgemma-2-E4B-it-MLX-8bit`로 확정됐다
     (2026-12-22 사용자 결정, 8.887GB, BF16 대비 chat top-1 98.12%,
     비전·오디오 인코더 BF16 유지). 다른 베이스로 바꾸지 마라.
     Studio 모델 선택에서 이 레포를 직접 지정할 수 없으면 보고하고 멈춰라.
   - `data/smoke/train.jsonl` 22건으로 몇 스텝만 학습해 loss가 찍히는지, 메모리 사용량이 얼마인지 기록
   - 어댑터 저장과 GGUF(q4_k_m) export가 되는지 확인하고, export한 GGUF를
     llama-server에 단독으로 올려 응답하는지까지 확인
   - 데이터셋 jsonl(messages 형식)이 Studio에 그대로 import되는지 확인.
     안 되면 변환 스크립트만 만들고 원본 jsonl은 바꾸지 마라.

## 2단계: 파일럿 학습 (맥북 Studio)

스모크 테스트 통과 후 `data/pilot/train.jsonl` 868건만으로 학습해라.
`data/pilot/valid.jsonl` 132건은 Studio에 올리지도, 학습에 넣지도 마라
(게이트 측정 전용이다). Studio가 데이터셋을 자동 분할하면 그 설정을 끄고,
끌 수 없으면 실제 학습에 쓰인 건수를 기록해 보고해라.
설정은 r=16, lr=1e-4, 3 epoch(`train_unsloth.py` 기본값과 동일),
batch 1×grad-accum 8 상당, max_seq 1024, non-thinking 템플릿, 답(JSON)에만 loss,
비전 타워 동결을 Studio 옵션에서 최대한 맞춰라. 옵션이 없거나 이름이 다르면
실제 설정값을 그대로 기록해 보고해라. 산출물: 학습 로그(loss 포함),
valid 평가 결과, 어댑터 폴더, GGUF 파일.

파일럿 게이트 — 하나라도 실패하면 본학습으로 가지 말고 원인부터 보고해라.

- JSON 파싱 실패 0건, 빈 응답 0건
- valid 응급 놓침 0건
- verdict 정확도가 학습 전 베이스라인보다 떨어지지 않음
  (베이스라인은 같은 valid·같은 조건으로 먼저 재 둘 것)

## 3단계: GGUF 검증 (산출물 받은 뒤)

1. GGUF를 llama-server에 단독으로 올려 기동되는지, mmproj 없이 붙는지 확인해라.
   PLE 텐서·비전 타워가 변환에서 어떻게 됐는지 파일 크기와 로드 로그로 근거를 남겨라.
2. 기존 Q4_K_M 베이스라인과 같은 조건(temperature 0, 같은 judge 프롬프트·오버라이드,
   `--models-max 1`)으로 valid와 기존 평가셋 회귀를 재라.
   조건이 하나라도 다르면 모델 단독 효과로 해석하지 말고 그 사실을 명시해라.
3. `models.jsonc` 운영 반영은 하지 마라. 프리셋 추가안만 제안해라.

## 본학습 (파일럿 게이트 통과 후에만)

- general/refuse/rewrite paraphrase 증강으로 full 4,000건을 채우는 안을 먼저 보고해라.
  라벨은 규칙 유지, 모델은 표현 변형만. 증강분도 평가셋 near-duplicate 제거를 다시 해라.
- Studio에서 `data/full/train.jsonl`만으로 2 epoch 학습
  (`data/full/valid.jsonl`은 학습에 넣지 마라. 파일럿과 같은 설정 기록 유지)
- 게이트는 파일럿과 동일. 새 held-out 문항으로 따로 재는 안을 함께 제안해라.

## 보고 형식

단계마다 아래를 표로 보고해라. 확인한 것과 확인하지 못한 것을 분리해라.

- 실행한 명령과 실제 출력 근거 (건수, loss, 지표)
- 게이트 통과/실패와 수치
- 만든 파일 목록과 경로
- 막힌 지점과 다음 선택지 (임의로 우회하지 마라)
