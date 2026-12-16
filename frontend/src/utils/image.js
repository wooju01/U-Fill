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
