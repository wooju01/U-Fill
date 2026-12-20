#!/usr/bin/env bash
# 약 봉투 사진 분석(F05)용 Surya 2.5 OCR 서버 (llama.cpp llama-server) — macOS·Linux용
# 옛 방식: 지금은 8080 라우터(models.jsonc의 surya 묶음)에서 같이 써서 따로 띄우지 않는다.
# 이 스크립트는 라우터를 못 쓰는 때의 디버깅용으로 남긴다.
# Windows는 같은 폴더의 start_surya_server.bat. 옵션은 bat과 같게 맞춘다.
#
# - 모델 파일 두 개를 처음 한 번 받는다 (약 840MB, https://huggingface.co/datalab-to/surya-ocr-2.5-gguf):
#     uvx --from huggingface_hub hf download datalab-to/surya-ocr-2.5-gguf \
#       surya-2.5-Q8_0.gguf surya-2.5-mmproj.gguf --local-dir ~/models/surya
# - --special 필수: Surya는 글자 배치 표시를 특수 토큰으로 낸다 (빠지면 결과가 깨짐)
# - --alias는 datalab-to/surya-ocr-2.5 그대로 (backend/.env의 OCR_MODEL과 같아야 백엔드가 받아들임)
# - 포트 8112: 팀 라우터(8080)·PaddleOCR-VL(8111)과 겹치지 않게. backend/.env의 OCR_BASE_URL=http://127.0.0.1:8112/v1
# - bat은 CPU로만 돌리지만, 맥(Apple Silicon)은 GPU(Metal)를 쓰는 편이 빨라 기본은 llama.cpp에 맡긴다.
#   CPU로만 돌리려면 SURYA_CPU=1
#
# 사용: ./scripts/ocr_bench/start_surya_server.sh
#       SURYA_DIR=~/다른경로 SURYA_PORT=8112 SURYA_CPU=1 ./scripts/ocr_bench/start_surya_server.sh
set -euo pipefail

DIR="${SURYA_DIR:-$HOME/models/surya}"
PORT="${SURYA_PORT:-8112}"
MODEL="$DIR/surya-2.5-Q8_0.gguf"
MMPROJ="$DIR/surya-2.5-mmproj.gguf"

if ! command -v llama-server >/dev/null 2>&1; then
  echo "llama-server가 없습니다. macOS: brew install llama.cpp" >&2
  exit 1
fi
for f in "$MODEL" "$MMPROJ"; do
  if [ ! -f "$f" ]; then
    echo "모델 파일이 없습니다: $f" >&2
    echo "받기: uvx --from huggingface_hub hf download datalab-to/surya-ocr-2.5-gguf surya-2.5-Q8_0.gguf surya-2.5-mmproj.gguf --local-dir \"$DIR\"" >&2
    exit 1
  fi
done

DEVICE_ARGS=()
if [ "${SURYA_CPU:-0}" = "1" ]; then
  DEVICE_ARGS=(--device none -ngl 0 --no-mmproj-offload)
fi

echo "Surya 2.5 OCR 서버 시작: http://127.0.0.1:${PORT} (확인: curl http://127.0.0.1:${PORT}/health)"
exec llama-server \
  -m "$MODEL" \
  --mmproj "$MMPROJ" \
  --alias datalab-to/surya-ocr-2.5 \
  --jinja --special \
  --parallel 1 \
  --ctx-size 16384 \
  --host 127.0.0.1 \
  --port "$PORT" \
  ${DEVICE_ARGS[@]+"${DEVICE_ARGS[@]}"}
