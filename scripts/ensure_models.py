#!/usr/bin/env python3
"""백엔드 서버 실행 전 준비: ini 만들기 + llama 서버 켜기 + 모델 확인·받기 + VRAM 맞춤.

1. models.jsonc(저장소 맨 위)에서 scripts/llm-models.ini를 만든다 (llama-server가 직접 읽음, 표준 라이브러리만)
2. llama 서버를 켜고, models.jsonc 순서대로 모델을 확인·받는다.
   gpu를 켠 모델은 전부(999)부터 조금씩 낮춰 올리며 VRAM에 맞는 값을 찾아
   models.local.jsonc(기계별, git 미포함)에 남긴다. 올리다 넘쳐도 서버는 살아 있다.

실행: python3 scripts/ensure_models.py (저장소 맨 위에서; Windows는 py scripts/ensure_models.py)
"""

import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BACKEND = ROOT / "backend"
sys.path.insert(0, str(BACKEND))

from app.prompts.loader import load_packs, render_ini

if __name__ == "__main__":
    ini = ROOT / "scripts" / "llm-models.ini"
    ini.write_text(render_ini(load_packs()), encoding="utf-8")
    print(f"씀: {ini}", flush=True)
    if shutil.which("uv") is None:
        print("uv가 없어 모델 확인·받기를 건너뜀. backend에서 직접 실행하세요:")
        print("  cd backend && uv run python -m app.core.llm_server ensure")
        sys.exit(1)
    # 받는 동안 진행 상황(모델 'x' 준비 중)이 바로 보이게 출력을 삼키지 않는다
    proc = subprocess.run(["uv", "run", "python", "-m", "app.core.llm_server", "ensure"], cwd=BACKEND)
    sys.exit(proc.returncode)
