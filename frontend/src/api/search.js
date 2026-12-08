import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F06 통합 검색
export const unifiedSearch = (q) => request(ENDPOINTS.search, { params: { q } })
