import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// 알약 사진으로 약 찾기: 앞면(필수)·뒷면(선택) 사진 → 읽은 생김새 + 일치도 순 후보 (CPU에서 한 장 약 90초)
export function identifyPill(front, back) {
  const formData = new FormData()
  formData.append('front', front)
  if (back) formData.append('back', back)
  return request(ENDPOINTS.pillIdentify, { method: 'POST', formData })
}
