import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F01 내 약 목록
export const listMyMeds = () => request(ENDPOINTS.myMeds)
export const addMyMed = (data) => request(ENDPOINTS.myMeds, { method: 'POST', json: data })
