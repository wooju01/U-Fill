import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F01 내 약 목록
export const listMedications = () => request(ENDPOINTS.medications)
export const addMedication = (data) => request(ENDPOINTS.medications, { method: 'POST', json: data })
