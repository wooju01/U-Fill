import { ROUTES } from '../constants/routes.js'

// 약 검색 화면의 탭별 마지막 검색(검색어·결과·스크롤)을 브라우저 탭 동안 기억한다
// 모양: { active: 'all', tabs: { all: { q, data, scrollY }, human: {...}, ... } }
const CACHE_KEY = 'ufill.search.v2'

export function loadSearchCache() {
  try {
    const c = JSON.parse(sessionStorage.getItem(CACHE_KEY))
    return c && c.tabs ? c : { active: 'all', tabs: {} }
  } catch {
    return { active: 'all', tabs: {} }
  }
}

export function saveSearchCache(value) {
  sessionStorage.setItem(CACHE_KEY, JSON.stringify(value))
}

// 탭 하나의 저장값만 바꾼다 (다른 탭 결과는 그대로). activate면 그 탭을 '마지막으로 본 탭'으로 둔다
export function saveTabCache(tab, patch, activate = true) {
  const c = loadSearchCache()
  if (activate) c.active = tab
  c.tabs[tab] = { ...(c.tabs[tab] || {}), ...patch }
  saveSearchCache(c)
}

// 마지막 검색 화면 주소 (없으면 빈 검색 화면)
export function lastSearchUrl() {
  const c = loadSearchCache()
  const q = c.tabs[c.active]?.q
  const params = new URLSearchParams(q ? { tab: c.active, q } : { tab: c.active })
  return `${ROUTES.search}?${params}`
}
