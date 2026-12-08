import { ROUTES } from '../constants/routes.js'

// 약 검색 화면의 마지막 검색(탭·검색어·결과·스크롤)을 브라우저 탭 동안 기억한다
const CACHE_KEY = 'ufill.search'

export function loadSearchCache() {
  try {
    return JSON.parse(sessionStorage.getItem(CACHE_KEY))
  } catch {
    return null
  }
}

export function saveSearchCache(value) {
  sessionStorage.setItem(CACHE_KEY, JSON.stringify(value))
}

// 마지막 검색 화면 주소 (없으면 빈 검색 화면)
export function lastSearchUrl() {
  const c = loadSearchCache()
  if (!c) return ROUTES.search
  const params = new URLSearchParams(c.q ? { tab: c.tab, q: c.q } : { tab: c.tab })
  return `${ROUTES.search}?${params}`
}
