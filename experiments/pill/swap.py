"""swap.py <라우터 포트> <사진>: 모델을 번갈아 불러 바꿔 올리는 시간을 잰다. 첫 요청(바꿔 올리기 + 읽기) - 바로 이은 요청(읽기, 같은 크기 다른 사진)."""
import base64, io, json, sys, time
import httpx
from PIL import Image, ImageOps
from prompts import SCHEMAS, TEXTS
from app.providers.vision.llamacpp import prepare_image
port, photo = sys.argv[1:3]
im = Image.open(photo).convert("RGB")
def jpg(i): b = io.BytesIO(); i.save(b, "JPEG", quality=95); return prepare_image(b.getvalue())[0]
pics = [jpg(im), jpg(ImageOps.mirror(im))]  # 앞 사진의 캐시를 쓰지 않게 좌우를 뒤집은 사진으로 견준다
def ask(m, j):
    p = {"model": m, "max_tokens": 200, "temperature": 0, "messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "data:image/jpeg;base64," + base64.b64encode(j).decode()}}, {"type": "text", "text": TEXTS["cur"]}]}],
         "response_format": {"type": "json_schema", "json_schema": {"name": "pill", "schema": SCHEMAS["cur"]}}}
    t = time.monotonic(); r = httpx.post(f"http://127.0.0.1:{port}/v1/chat/completions", json=p, timeout=900); r.raise_for_status(); return time.monotonic() - t
for i in range(4):
    for m in ("qwen35", "olm"):
        a = ask(m, pics[0]); b = ask(m, pics[1]); print(f"{i} {m}: 첫 요청 {a:.1f}초, 바로 이어서 {b:.1f}초, 바꿔 올리기 {a-b:.1f}초", flush=True)
