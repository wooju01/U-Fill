import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F10 약·음식 주의 정보
export const getFoodCautions = (drugId) => request(ENDPOINTS.foods, { params: { drug_id: drugId } })
