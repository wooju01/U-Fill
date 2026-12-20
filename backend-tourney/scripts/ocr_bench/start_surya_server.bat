@echo off
REM llama.cpp server for Surya 2.5 (used by ocr_benchmark.py ENGINE = "surya_llamacpp")
REM Legacy: OCR now runs on the 8080 router (models.jsonc surya preset). Kept for debugging only.
REM Download once into %USERPROFILE%\models\surya from https://huggingface.co/datalab-to/surya-ocr-2.5-gguf
REM   surya-2.5-Q8_0.gguf + surya-2.5-mmproj.gguf
REM --special is required (Surya returns layout labels as special tokens).
REM --alias must be datalab-to/surya-ocr-2.5 or the surya package refuses the server.
REM Port 8112 so it does not clash with the team router (8080) or PaddleOCR-VL (8111).
REM --device none, -ngl 0, --no-mmproj-offload: run on CPU only.

set "LLAMA_SERVER=llama-server"
where llama-server >nul 2>nul
if errorlevel 1 set "LLAMA_SERVER=%LOCALAPPDATA%\Microsoft\WinGet\Packages\ggml.llamacpp_Microsoft.Winget.Source_8wekyb3d8bbwe\llama-server.exe"
set "M=%USERPROFILE%\models\surya"

"%LLAMA_SERVER%" -m "%M%\surya-2.5-Q8_0.gguf" --mmproj "%M%\surya-2.5-mmproj.gguf" --alias datalab-to/surya-ocr-2.5 --jinja --special --parallel 1 --ctx-size 16384 --host 127.0.0.1 --port 8112 --device none -ngl 0 --no-mmproj-offload
