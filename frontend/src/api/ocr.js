import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F05 약 봉투 사진 분석
export function analyzeEnvelope(file) {
  const formData = new FormData()
  formData.append('image', file)
  return request(ENDPOINTS.ocrEnvelope, { method: 'POST', formData })
}
