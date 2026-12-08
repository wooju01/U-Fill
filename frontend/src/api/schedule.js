import { request } from './client.js'

// F11 하루 복용 일정 정리
export const buildSchedule = (items) => request('/api/v1/schedule', { method: 'POST', json: { items } })
