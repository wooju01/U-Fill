#!/usr/bin/env bash
# llama.cpp llama-server 2개 실행 자리 (채팅 / 임베딩, 포트 분리)
# 지금 단계에서는 USE_MOCK=true로 개발하므로 모두 주석 처리해 둔다.
# 포트는 backend/.env의 CHAT_BASE_URL, EMBED_BASE_URL과 맞춘다.
set -euo pipefail

# MODELS_DIR="${MODELS_DIR:-./models}"

# 채팅: MedGemma 4B GGUF → CHAT_BASE_URL (예: http://localhost:8080/v1)
# llama-server -m "$MODELS_DIR/medgemma-4b.gguf" --port 8080 &

# 임베딩: bge-m3 GGUF → EMBED_BASE_URL (예: http://localhost:8081/v1)
# llama-server -m "$MODELS_DIR/bge-m3.gguf" --port 8081 --embedding &

# wait

echo "LLM 서버 실행은 아직 비활성화되어 있습니다. (USE_MOCK=true)"
