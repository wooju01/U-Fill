import { request } from './client.js'

// F12 복용 상태 요약
export const getSummary = () => request('/api/v1/summary')
