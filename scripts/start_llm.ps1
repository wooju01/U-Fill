# llama.cpp llama-server를 라우터 모드로 실행한다 (Windows PowerShell용, scripts/start_llm.sh와 같은 동작)
#
# - 포트 하나(기본 8080)에서 models.jsonc의 모델들을 교체하며 처리한다. 임베딩 서버를 따로 띄우지 않는다
# - 모델 목록·옵션은 scripts/llm-models.ini (models.jsonc에서 만듦. 모델은 Hugging Face에서 자동으로 받아 캐시에 저장)
# - LLM_MODELS_MAX=1(기본): 한 번에 하나만 올리고, 다른 모델 요청이 오면 교체한다
# - backend/.env: LLM_BASE_URL=http://localhost:8080/v1, CHAT_MODEL=medgemma, EMBED_MODEL=bge-m3
#
# 설치: winget install llama.cpp   (라우터 모드 --models-preset이 있는 최신 버전 필요)
# 사용: .\scripts\start_llm.ps1
#       $env:LLM_PORT=8080; $env:LLM_MODELS_MAX=2; .\scripts\start_llm.ps1
# 실행이 막히면: Set-ExecutionPolicy -Scope CurrentUser RemoteSigned

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$Port = if ($env:LLM_PORT) { $env:LLM_PORT } else { "8080" }
$ModelsMax = if ($env:LLM_MODELS_MAX) { $env:LLM_MODELS_MAX } else { "1" }

if (-not (Get-Command llama-server -ErrorAction SilentlyContinue)) {
    Write-Error "llama-server가 없습니다. 설치: winget install llama.cpp (설치 후 터미널을 다시 여세요)"
    exit 1
}

Write-Host "llama-server 라우터 시작: http://127.0.0.1:$Port (동시에 올릴 모델 수: $ModelsMax)"
llama-server `
    --models-preset "$ScriptDir\llm-models.ini" `
    --models-max $ModelsMax `
    --host 127.0.0.1 `
    --port $Port
