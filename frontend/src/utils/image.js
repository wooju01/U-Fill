// 아이폰 기본 사진(HEIC·HEIF)인지 — 브라우저가 형식을 비워 보낼 때가 있어 파일 이름도 본다
const isHeic = (file) => /image\/hei[cf]/i.test(file.type) || /\.hei[cf]$/i.test(file.name)

// HEIC 사진이면 고르는 순간 JPG로 바꾼다 (사용자 결정 A). Chrome은 HEIC를 화면에 띄우지 못해서,
// 바꾼 JPG로 미리보기·알약 모양으로 자르기·서버로 보내기를 모두 지금과 똑같이 한다.
// 크기는 원본 그대로, 회전은 사진에 적용되고, 촬영 위치 같은 EXIF는 남지 않는다. 라이브러리(약 3MB)는 HEIC일 때만 불러온다.
// heic-to(LGPL-3.0, 새 libheif)를 쓴다 — heic2any(2020년 libheif)는 요즘 아이폰 사진을 'ERR_LIBHEIF format not supported'로 못 읽음 (실측, 4장 모두)
export async function toJpegIfHeic(file) {
  if (!file || !isHeic(file)) return file
  const { heicTo } = await import('heic-to')
  const blob = await heicTo({ blob: file, type: 'image/jpeg', quality: 0.95 })
  return new File([blob], file.name.replace(/\.hei[cf]$/i, '') + '.jpg', { type: 'image/jpeg' })
}

// 서버가 받는 사진 크기 (backend/app/routers/_image.py의 MAX_IMAGE_BYTES와 같은 값)
const MAX_UPLOAD_BYTES = 10 * 1024 * 1024

// 채팅 사진은 약 봉투 화면처럼 원본을 그대로 보낸다 — 줄이면 글자를 다르게 읽어 결과가 달라진다.
// 서버가 받지 못하는 10MB 넘는 사진만 줄인다 (서버가 OCR에 쓰는 크기 3072px까지만)
export const fitUploadLimit = async (file) => (file.size > MAX_UPLOAD_BYTES ? shrinkImage(file, 3072, 0.9) : file)

// 사진을 브라우저에서 줄인다.
// 긴 쪽을 maxSide 픽셀 이하로, JPEG로 다시 저장한다. 줄일 수 없으면 원본을 그대로 쓴다.
export async function shrinkImage(file, maxSide = 1600, quality = 0.85) {
  try {
    const bitmap = await createImageBitmap(file)
    const scale = Math.min(1, maxSide / Math.max(bitmap.width, bitmap.height))
    const canvas = document.createElement('canvas')
    canvas.width = Math.round(bitmap.width * scale)
    canvas.height = Math.round(bitmap.height * scale)
    canvas.getContext('2d').drawImage(bitmap, 0, 0, canvas.width, canvas.height)
    bitmap.close?.()
    const blob = await new Promise((resolve) => canvas.toBlob(resolve, 'image/jpeg', quality))
    return blob && blob.size < file.size ? blob : file
  } catch {
    return file
  }
}

// 알약 모양(sel: 사진 원본 픽셀 기준 { cx, cy, rx, ry, angle(라디안), kind: 'round'|'oval'|'capsule' })의 길을 ctx에 그린다.
// (ox, oy)는 캔버스 왼쪽 위의 원본 좌표, grow는 가장자리를 조금 넉넉히 남기는 배율
function shapePath(ctx, sel, ox, oy, grow = 1) {
  const rx = sel.rx * grow
  const ry = sel.ry * grow
  ctx.save()
  ctx.translate(sel.cx - ox, sel.cy - oy)
  ctx.rotate(sel.angle)
  ctx.beginPath()
  if (sel.kind === 'capsule') {
    // 양 끝이 둥근 막대: 짧은 쪽 반지름으로 둥글린다
    const r = Math.min(rx, ry)
    if (rx >= ry) {
      ctx.moveTo(-rx + r, -ry)
      ctx.lineTo(rx - r, -ry)
      ctx.arc(rx - r, 0, r, -Math.PI / 2, Math.PI / 2)
      ctx.lineTo(-rx + r, ry)
      ctx.arc(-rx + r, 0, r, Math.PI / 2, (Math.PI * 3) / 2)
    } else {
      ctx.moveTo(rx, -ry + r)
      ctx.lineTo(rx, ry - r)
      ctx.arc(0, ry - r, r, 0, Math.PI)
      ctx.lineTo(-rx, -ry + r)
      ctx.arc(0, -ry + r, r, Math.PI, Math.PI * 2)
    }
  } else {
    ctx.ellipse(0, 0, rx, ry, 0, 0, Math.PI * 2)
  }
  ctx.closePath()
  ctx.restore()
}

// 돌린 모양을 감싸는 네모의 반폭·반높이
export function shapeHalfSize(sel) {
  const c = Math.abs(Math.cos(sel.angle))
  const s = Math.abs(Math.sin(sel.angle))
  if (sel.kind === 'capsule') return { hw: sel.rx * c + sel.ry * s, hh: sel.rx * s + sel.ry * c }
  return { hw: Math.hypot(sel.rx * c, sel.ry * s), hh: Math.hypot(sel.rx * s, sel.ry * c) }
}

// 가장자리 여유 (알약 테두리가 잘리지 않게)
const SHAPE_GROW = 1.04
// 이보다 덜 기울었으면 세우지 않는다 (똑바로 선 알약은 그대로 보냄)
const TILT_LIMIT = (15 * Math.PI) / 180

// 세울 각도: 길쭉한 알약은 가로로 눕히기만 하면 되니 -90~90도, 원형은 사용자가 맞춘 '글자 위쪽'(▲)까지 -180~180도
export function tiltOf(sel) {
  const turn = sel.kind === 'round' ? Math.PI * 2 : Math.PI
  let a = sel.angle % turn
  if (a > turn / 2) a -= turn
  if (a <= -turn / 2) a += turn
  return Math.abs(a) > TILT_LIMIT ? a : 0
}

// 알약 사진은 고른 모양만 원본 해상도로 잘라 보낸다 (사용자 결정 2026-12-22). 돌려주는 값 { file, turned }. 모양 바깥은 바깥 배경의 가운데 색(중앙값)으로 칠해
// 포장·은박 글자가 AI에게 가지 않게 한다 — 흰색으로 칠하면 서버의 밝기 판정(가장자리 밝기)이 틀어진다.
// 실측(맥시부펜, 네모 160×186): 네모면 은박 제조번호를 각인 '250'으로 읽고, 타원 바깥을 칠하면 'MXD'를 바로 읽음
// 기울어진 알약(15도 넘게)은 그린 모양의 기울기만큼 세워 보낸다(turned) — 실측(알약 4개 사진): 세로로 누운 펜잘은 그대로면 'P1111',
// 세우면 'PENZAL'. 세운 알약은 글자가 거꾸로일 수 있어 서버가 못 읽으면 뒤집어 한 번 더 읽는다
export async function cropShape(file, sel) {
  const bitmap = await createImageBitmap(file, { imageOrientation: 'from-image' })
  const { hw, hh } = shapeHalfSize({ ...sel, rx: sel.rx * SHAPE_GROW, ry: sel.ry * SHAPE_GROW })
  const x0 = Math.max(0, Math.floor(sel.cx - hw - 2))
  const y0 = Math.max(0, Math.floor(sel.cy - hh - 2))
  const x1 = Math.min(bitmap.width, Math.ceil(sel.cx + hw + 2))
  const y1 = Math.min(bitmap.height, Math.ceil(sel.cy + hh + 2))
  const w = Math.max(1, x1 - x0)
  const h = Math.max(1, y1 - y0)

  const src = document.createElement('canvas')
  src.width = w
  src.height = h
  const sctx = src.getContext('2d', { willReadFrequently: true })
  sctx.drawImage(bitmap, x0, y0, w, h, 0, 0, w, h)
  bitmap.close?.()

  // 모양 바깥 픽셀의 가운데 색 (많으면 골고루 2만 개만 본다)
  const shape = document.createElement('canvas')
  shape.width = w
  shape.height = h
  const mctx = shape.getContext('2d', { willReadFrequently: true })
  shapePath(mctx, sel, x0, y0, SHAPE_GROW)
  mctx.fill()
  const px = sctx.getImageData(0, 0, w, h).data
  const inside = mctx.getImageData(0, 0, w, h).data
  const step = Math.max(1, Math.floor((w * h) / 20000))
  const ch = [[], [], []]
  for (let i = 0; i < w * h; i += step) {
    if (inside[i * 4 + 3] >= 128) continue
    ch[0].push(px[i * 4])
    ch[1].push(px[i * 4 + 1])
    ch[2].push(px[i * 4 + 2])
  }
  const mid = (a) => (a.length ? a.sort((p, q) => p - q)[a.length >> 1] : 128)
  const fill = `rgb(${mid(ch[0])}, ${mid(ch[1])}, ${mid(ch[2])})`

  const out = document.createElement('canvas')
  out.width = w
  out.height = h
  const octx = out.getContext('2d')
  octx.fillStyle = fill
  octx.fillRect(0, 0, w, h)
  shapePath(octx, sel, x0, y0, SHAPE_GROW)
  octx.clip()
  octx.drawImage(src, 0, 0)

  // 기울어진 알약은 세운다 (모자라는 귀퉁이는 같은 배경색)
  const tilt = tiltOf(sel)
  let done = out
  if (tilt) {
    const c = Math.abs(Math.cos(tilt))
    const s = Math.abs(Math.sin(tilt))
    done = document.createElement('canvas')
    done.width = Math.ceil(w * c + h * s)
    done.height = Math.ceil(w * s + h * c)
    const rctx = done.getContext('2d')
    rctx.fillStyle = fill
    rctx.fillRect(0, 0, done.width, done.height)
    rctx.translate(done.width / 2, done.height / 2)
    rctx.rotate(-tilt)
    rctx.drawImage(out, -w / 2, -h / 2)
  }
  const blob = await new Promise((resolve) => done.toBlob(resolve, 'image/jpeg', 0.95))
  if (!blob) throw new Error('사진을 자르지 못했어요.')
  return { file: new File([blob], 'pill.jpg', { type: 'image/jpeg' }), turned: tilt !== 0 }
}
