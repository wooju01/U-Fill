import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F08 병용금기 + F09 효능군 중복. explain이 false면 AI 설명 없이 판정 결과만 바로 받는다
export const checkInteractions = (drugIds, explain = true) =>
  request(ENDPOINTS.interactions, { method: 'POST', json: { drug_ids: drugIds, explain } })
