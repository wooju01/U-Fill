import { request } from './client.js'

// F01 내 약 목록
export const listMyMeds = () => request('/api/v1/my-meds')
export const addMyMed = (data) => request('/api/v1/my-meds', { method: 'POST', json: data })

export const TIME_SLOTS = ['아침', '점심', '저녁', '자기전']
