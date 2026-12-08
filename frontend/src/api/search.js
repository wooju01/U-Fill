import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F06 통합 검색
export const unifiedSearch = (q, topK = 20) => request(ENDPOINTS.search, { params: { q, top_k: topK } })
