import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// 민감정보 동의서. 제목·전문·버전은 서버가 주고, 지금 버전에 동의했는지(agreed)도 함께 온다
// 건강정보 저장 동의 하나로 심평원 PDF 가져오기·약 봉투 사진을 함께 받는다
export const HEALTH_INFO_CONSENT = 'health_info'
export const getConsent = (key) => request(ENDPOINTS.consent(key))
export const agreeConsent = (key, version) => request(ENDPOINTS.consent(key), { method: 'POST', json: { version } })
export const withdrawConsent = (key) => request(ENDPOINTS.consent(key), { method: 'DELETE' })
