import { request } from './client.js'

// F10 약·음식 주의 정보
export const getFoodCautions = (drugId) => request('/api/v1/foods', { params: { drug_id: drugId } })
