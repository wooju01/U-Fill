import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F11 하루 복용 일정 정리
export const buildSchedule = (items) => request(ENDPOINTS.schedule, { method: 'POST', json: { items } })
