import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F01 내 약 목록
export const listMedications = () => request(ENDPOINTS.medications)
// 오늘 먹는 약만 (복용 요약과 같은 기준)
export const listCurrentMedications = () => request(ENDPOINTS.medicationsCurrent)
// 복용 주의: 최근 한 달 동안 먹은 약. retry는 전에 실패한 식약처 조회를 다시 시도
export const getMedicationCautions = (retry = false) =>
  request(ENDPOINTS.medicationsCautions, { params: { retry } })
export const getMedicationCautionCombinations = () => request(ENDPOINTS.medicationsCautionCombinations)
export const addMedication = (data) => request(ENDPOINTS.medications, { method: 'POST', json: data })
export const listCareVisits = () => request(ENDPOINTS.medicationsVisits)
export const updateMedication = (id, data) => request(ENDPOINTS.medicationOne(id), { method: 'PUT', json: data })
export const deleteMedication = (id) => request(ENDPOINTS.medicationOne(id), { method: 'DELETE' })
export const deleteMedicationDate = (date) => request(ENDPOINTS.medicationByDate(date), { method: 'DELETE' })
export const addCareVisit = (data) => request(ENDPOINTS.medicationsVisits, { method: 'POST', json: data })
export const updateCareVisit = (id, data) => request(ENDPOINTS.medicationVisitOne(id), { method: 'PUT', json: data })
export const deleteCareVisit = (id) => request(ENDPOINTS.medicationVisitOne(id), { method: 'DELETE' })
export const listDateMemos = () => request(ENDPOINTS.medicationsDateMemos)
export const upsertDateMemo = (date, text) => request(ENDPOINTS.dateMemoOne(date), { method: 'PUT', json: { text } })
