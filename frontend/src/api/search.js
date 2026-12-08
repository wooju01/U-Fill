import { request } from './client.js'

// F06 통합 검색
export const unifiedSearch = (q) => request('/api/v1/search', { params: { q } })
