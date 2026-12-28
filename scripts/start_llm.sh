#!/usr/bin/env bash
# llama.cpp llama-server를 라우터 모드로 실행한다 (포트 하나, 모델 교체 방식)
#
# - 모델 목록·옵션은 models.jsonc(저장소 맨 위)에서 만든다
#   (바꾸면 python3 scripts/ensure_models.py로 scripts/llm-models.ini를 다시 만든다)
# - 요청의 "model" 값에 따라 필요한 모델을 자동으로 올린다
# - LLM_MODELS_MAX=1(기본): 한 번에 하나만 올리고, 다른 모델 요청이 오면 교체한다
#   느리면 LLM_MODELS_MAX=2로 실행해 두 모델을 모두 올려 둘 수 있다
# - 포트는 backend/.env의 LLM_BASE_URL과 맞춘다 (기본 8080)
#
# 사용: ./scripts/start_llm.sh
#       LLM_PORT=8080 LLM_MODELS_MAX=2 ./scripts/start_llm.sh
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PORT="${LLM_PORT:-8080}"
MODELS_MAX="${LLM_MODELS_MAX:-1}"

if ! command -v llama-server >/dev/null 2>&1; then
  echo "llama-server가 없습니다. macOS: brew install llama.cpp" >&2
  exit 1
fi

echo "llama-server 라우터 시작: http://127.0.0.1:${PORT} (동시에 올릴 모델 수: ${MODELS_MAX})"
exec llama-server \
  --models-preset "${SCRIPT_DIR}/llm-models.ini" \
  --models-max "${MODELS_MAX}" \
  --host 127.0.0.1 \
  --port "${PORT}"
