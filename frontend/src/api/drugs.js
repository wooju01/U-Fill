import { request } from './client.js'

// F02 사람 / F03 동물 / F04 건강기능식품 — 종류별 경로
const BASE = {
  human: '/api/v1/drugs/human',
  animal: '/api/v1/drugs/animal',
  supplement: '/api/v1/supplements',
}

export const KIND_LABELS = { human: '사람 약', animal: '동물용 약', supplement: '건강기능식품' }

export const searchDrugs = (kind, q = '') => request(BASE[kind], { params: { q } })
export const getDrug = (kind, id) => request(`${BASE[kind]}/${id}`)
