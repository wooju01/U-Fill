import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// 알약 사진으로 약 찾기 — 화면이 차례로 부른다. 사진은 알약 한 알만 자른 것 (앞면 필수, 뒷면 선택)

function photos(front, back) {
  const formData = new FormData()
  formData.append('front', front)
  if (back) formData.append('back', back)
  return formData
}

// ① 겉모습(모양·색·분할선·제형): Qwen3.5-4B, M1 GPU
export function readPillLook(front, back) {
  return request(ENDPOINTS.pillLook, { method: 'POST', formData: photos(front, back) })
}

// ② 각인: ①과 같은 Qwen3.5-4B에 각인만 따로 묻는다 (모델을 바꿔 올리지 않음)
// turned: 알약 기울기만큼 세워 보낸 면 { front, back } — 못 읽으면 서버가 뒤집어 한 번 더 읽는다
export function readPillImprint(front, back, turned = {}) {
  const formData = photos(front, back)
  if (turned.front) formData.append('front_turned', 'true')
  if (back && turned.back) formData.append('back_turned', 'true')
  return request(ENDPOINTS.pillImprint, { method: 'POST', formData })
}

// ③ 약 찾기: AI를 부르지 않는다 (front·back은 { imprint, shape, color, line, form })
export function findPillCandidates(front, back) {
  return request(ENDPOINTS.pillCandidates, { method: 'POST', json: { front, back: back ?? null } })
}
