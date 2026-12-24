"""자른 사진을 빛이 적은 것처럼 어둡게 만들고(선형 빛 × f + 센서 잡음), 밝기만 올린 것도 만든다. 밝기·흐림 수치도 낸다."""
import cv2, os, json, numpy as np
from pathlib import Path
W = Path(os.environ["PILL_WORK"]); out = W / "dark"; out.mkdir(exist_ok=True)
lin = lambda x: np.power(x / 255.0, 2.2); enc = lambda x: np.clip(np.power(np.clip(x, 0, 1), 1 / 2.2) * 255, 0, 255).astype(np.uint8)
rng = np.random.default_rng(0)
def edge(img):  # 알약 바깥(네 모서리 쪽)의 밝기: 가운데 타원 밖
    g = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY); h, w = g.shape; y, x = np.ogrid[:h, :w]
    o = ((x - w / 2) / (w / 2)) ** 2 + ((y - h / 2) / (h / 2)) ** 2 > 1
    return float(np.median(g[o])), float(np.median(g[~o])), float(np.percentile(g, 95))
def sharp(img):
    g = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY); k = 512 / max(g.shape); g = cv2.resize(g, None, fx=k, fy=k, interpolation=cv2.INTER_AREA) if k < 1 else g
    return float(cv2.Laplacian(g, cv2.CV_64F).var())
def fix(img, target=110):  # 바깥 밝기가 target이 되게 빛을 곱한다 (최대 8배)
    e = max(edge(img)[0], 1); g = min(8.0, (target / e) ** 2.2); return enc(lin(img.astype(np.float32)) * max(1, g)), g
rows = []
for f in sorted((W / "crops").glob("*.jpg")):
    im = cv2.imread(str(f)); rows.append((f.stem, "원본", 1, *edge(im), sharp(im)))
    for n, k in (("L1", .25), ("L2", .08), ("L3", .025)):
        l = lin(im.astype(np.float32)) * k; l = l + rng.normal(0, 1, l.shape) * np.sqrt(l * .0004 + 1e-6)
        ok, buf = cv2.imencode(".jpg", enc(l), [cv2.IMWRITE_JPEG_QUALITY, 90]); d = cv2.imdecode(buf, 1)
        fx, g = fix(d); cv2.imwrite(str(out / f"{f.stem}__{n}.jpg"), d, [1, 95]); cv2.imwrite(str(out / f"{f.stem}__{n}fix.jpg"), fx, [1, 95])
        rows.append((f.stem, n, round(g, 1), *edge(d), sharp(d)))
    for s in (2, 5): rows.append((f.stem, f"흐림{s}", 1, *edge(im), sharp(cv2.GaussianBlur(im, (0, 0), s * max(im.shape) / 512))))
print("사진 종류 보정배수 | 바깥 가운데 상위5% 선명도")
for r in rows: print(r[0], r[1], r[2], "|", *(round(v) for v in r[3:]))
v = [np.hstack([cv2.resize(cv2.imread(str(out / f"{p}__{n}.jpg")), (200, 200)) for n in ("L1", "L1fix", "L2", "L2fix", "L3", "L3fix")]) for p in ("0671", "0672b", "0674", "0672c")]
cv2.imwrite(str(W / "dark_view.jpg"), np.vstack(v))
