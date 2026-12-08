import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F02 사람 / F03 동물 / F04 건강기능식품 — kind에 따라 경로가 달라진다
export const searchDrugs = (kind, q = '') => request(ENDPOINTS.drugs[kind], { params: { q } })
export const getDrug = (kind, id) => request(`${ENDPOINTS.drugs[kind]}/${id}`)
