// 사진을 보내기 전에 브라우저에서 줄인다 (휴대폰 사진은 수 MB라 올리는 데 오래 걸림).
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
