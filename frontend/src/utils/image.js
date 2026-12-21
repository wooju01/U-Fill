// 아이폰 기본 사진(HEIC·HEIF)인지 — 브라우저가 형식을 비워 보낼 때가 있어 파일 이름도 본다
const isHeic = (file) => /image\/hei[cf]/i.test(file.type) || /\.hei[cf]$/i.test(file.name)

// HEIC 사진이면 고르는 순간 JPG로 바꾼다 (사용자 결정 A). Chrome은 HEIC를 화면에 띄우지 못해서,
// 바꾼 JPG로 미리보기·네모로 자르기·서버로 보내기를 모두 지금과 똑같이 한다.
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

// 사진에서 고른 네모 부분만 원본 해상도 그대로 잘라 JPEG로 만든다 (알약 사진: 알약 하나만 AI에게 보냄).
// box는 사진 크기에 대한 비율(0~1) {x, y, w, h}. 휴대폰 사진의 회전 정보는 화면에 보이는 방향대로 맞춘다.
// 실측(2026-12-18): 사진 전체를 1024px로 줄이면 각인 MXD가 너무 작아 못 읽고, 알약 하나를 잘라 보내면 3장 중 2장을 읽음
export async function cropImage(file, box) {
  const bitmap = await createImageBitmap(file, { imageOrientation: 'from-image' })
  const sx = Math.round(box.x * bitmap.width)
  const sy = Math.round(box.y * bitmap.height)
  const sw = Math.max(1, Math.round(box.w * bitmap.width))
  const sh = Math.max(1, Math.round(box.h * bitmap.height))
  const canvas = document.createElement('canvas')
  canvas.width = sw
  canvas.height = sh
  canvas.getContext('2d').drawImage(bitmap, sx, sy, sw, sh, 0, 0, sw, sh)
  bitmap.close?.()
  const blob = await new Promise((resolve) => canvas.toBlob(resolve, 'image/jpeg', 0.95))
  if (!blob) throw new Error('사진을 자르지 못했어요.')
  return new File([blob], 'pill.jpg', { type: 'image/jpeg' })
}
