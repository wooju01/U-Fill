import { request } from './client.js'

// F08 병용금기 + F09 효능군 중복
export const checkInteractions = (drugIds) =>
  request('/api/v1/interactions', { method: 'POST', json: { drug_ids: drugIds } })
