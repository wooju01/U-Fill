"""read.py <이름표> <포트> <프롬프트,...> <사진 폴더>: 폴더의 사진을 프롬프트마다 읽혀 한 줄 JSON으로 낸다."""
import base64, io, json, sys, time
from pathlib import Path
import httpx
from PIL import Image
from prompts import SCHEMAS, TEXTS
from PIL import ImageOps
from app.providers.vision.llamacpp import to_imprint, to_look
def prepare_image(data):  # 시험 때와 같게: 밝기를 바꾸지 않고 긴 쪽 1024px로만 맞춘다 (앱은 어두우면 밝기를 올림)
    img = ImageOps.exif_transpose(Image.open(io.BytesIO(data))).convert("RGB"); img.thumbnail((1024, 1024))
    out = io.BytesIO(); img.save(out, format="JPEG", quality=90); return out.getvalue()
label, port, kinds, folder = sys.argv[1:5]
def ask(jpeg, kind):
    p = {"model": label, "max_tokens": 200, "temperature": 0, "messages": [{"role": "user", "content": [
        {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64," + base64.b64encode(jpeg).decode()}}, {"type": "text", "text": TEXTS[kind]}]}]}
    if SCHEMAS[kind]: p["response_format"] = {"type": "json_schema", "json_schema": {"name": "pill", "schema": SCHEMAS[kind]}}
    t = time.monotonic(); r = httpx.post(f"http://127.0.0.1:{port}/v1/chat/completions", json=p, timeout=600); r.raise_for_status()
    return r.json()["choices"][0]["message"]["content"], round(time.monotonic() - t, 1)
def tidy(kind, raw):
    if kind in ("b", "b2"):  # 글자만 오면 그대로, { }가 있으면 imprint, 둘 다 아니면 빈칸
        s = raw.strip()
        if "{" in s:
            try: return {"imprint": str(json.loads(s[s.index("{"):s.rindex("}") + 1]).get("imprint") or "")}
            except ValueError: return {"imprint": ""}
        return {"imprint": s}
    d = json.loads(raw)
    if kind == "p1": return {"imprint": "", "shape": d["shape"], "color": d["color"], "line": d["split_line"], "form": d["form"]}
    if kind in ("cur", "p1en"): return {**to_look(d).model_dump(), "imprint": to_imprint(d) if kind == "cur" else ""}
    return d
b = io.BytesIO(); Image.new("RGB", (400, 400), "gray").save(b, "JPEG"); ask(b.getvalue(), "cur")
for kind in kinds.split(","):
    for f in sorted(Path(folder).glob("*.jpg")):
        try: raw, sec = ask(prepare_image(f.read_bytes()), kind)
        except httpx.HTTPError as e: print(json.dumps({"kind": kind, "photo": f.stem, "error": repr(e)}), flush=True); continue
        try: out = tidy(kind, raw)
        except Exception as e: out = {"imprint": "", "bad": repr(e)}
        print(json.dumps({"model": label, "kind": kind, "photo": f.stem, "sec": sec, "out": out, "raw": raw}, ensure_ascii=False), flush=True)
