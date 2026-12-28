import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F02 사람 / F03 동물 / F04 건강기능식품 — kind에 따라 경로가 달라진다
export const searchDrugs = (kind, q = '') => request(ENDPOINTS.drugs[kind], { params: { q } })
// 사람 약 이름 → 약 번호 ({이름: 번호}, 못 찾은 이름은 빠짐). 약 봉투 화면에서 이름을 누르면 상세 화면을 연다
export const findHumanDrugIds = (names) => request(ENDPOINTS.drugHumanIds, { method: 'POST', json: { names } })
// 사람 약 이름 하나 → { id, fetched }. 우리 약 데이터에 없으면 서버가 공공 API에서 찾아 저장한다 (내 정보 화면)
export const resolveHumanDrug = (name) => request(ENDPOINTS.drugHumanResolve, { method: 'POST', json: { name } })
export const getDrug = (kind, id) => request(`${ENDPOINTS.drugs[kind]}/${id}`)
// 사람 약 병용금기 (식약처 DUR 실시간 조회)
export const getComboTaboos = (id) => request(`${ENDPOINTS.drugs.human}/${id}${ENDPOINTS.comboTaboos}`)
