import { useSyncExternalStore } from 'react'
// '../api'에서 가져오면 api/auth.js와 서로 물려서 파일에서 바로 가져온다
import { searchDrugs } from '../api/drugs.js'
import { streamSearch } from '../api/search.js'
import { ROUTES } from '../constants/routes.js'

// 약 검색 화면 상태(탭별 입력한 글자·검색어·결과·결과 안에서 찾는 말·쪽·스크롤). 화면 밖에 두어 다른 메뉴에 갔다 와도 그대로 보인다.
// - 검색하는 중에 다른 메뉴로 가도 검색은 계속되고, 돌아오면 이어서 보인다
// - 새로고침해도 남게 sessionStorage에도 둔다 (브라우저 탭을 닫거나 로그인·로그아웃하면 지움)
const CACHE_KEY = 'ufill.search.v2'
const EMPTY_TAB = { q: '', input: '', data: null, error: null, loading: false, refine: '', page: 1, scrollY: 0 }
const EMPTY = { active: 'all', scope: 'human', tabs: {} }

// 다 받지 못한 결과·오류는 남기지 않는다 (새로고침하면 요청이 끊기므로 다시 검색한다)
function toStored(t) {
  const { error: _error, loading, data, ...rest } = t
  return { ...rest, data: loading || data?.pending ? null : data }
}

function load() {
  try {
    const c = JSON.parse(sessionStorage.getItem(CACHE_KEY))
    if (!c?.tabs) return EMPTY
    const tabs = Object.fromEntries(
      Object.entries(c.tabs).map(([key, t]) => [key, { ...EMPTY_TAB, input: t.q ?? '', ...t }]),
    )
    return { active: c.active ?? 'all', scope: c.scope ?? 'human', tabs }
  } catch {
    return EMPTY
  }
}

let state = load()
// 탭마다 가장 최근 검색 번호. 늦게 온 예전 검색 결과가 덮지 않게 한다
const runs = {}
const listeners = new Set()

function persist() {
  try {
    const tabs = Object.fromEntries(Object.entries(state.tabs).map(([key, t]) => [key, toStored(t)]))
    sessionStorage.setItem(CACHE_KEY, JSON.stringify({ ...state, tabs }))
  } catch {
    // 결과가 커서 저장하지 못해도 메뉴를 오가는 동안은 메모리에 남아 있다
  }
}
// 글자 하나·스크롤 한 번마다 저장하면 느려서, 새로고침 직전에 한 번 저장한다
window.addEventListener('pagehide', persist)

function set(next) {
  state = { ...state, ...next }
  listeners.forEach((fn) => fn())
}

function patchTab(tab, patch) {
  set({ tabs: { ...state.tabs, [tab]: { ...searchTab(tab), ...patch } } })
}

function subscribe(fn) {
  listeners.add(fn)
  return () => listeners.delete(fn)
}

export function useSearchState() {
  return useSyncExternalStore(subscribe, () => state)
}

export const searchTab = (tab) => state.tabs[tab] ?? EMPTY_TAB

export const setSearchActive = (active) => state.active !== active && set({ active })
export const setSearchScope = (scope) => set({ scope })
export const setSearchInput = (tab, input) => patchTab(tab, { input })
// 결과 안에서 찾기: 받아 둔 결과를 좁히므로 첫 쪽부터 다시 본다 (새로 검색하면 지워진다)
export const setSearchRefine = (tab, refine) => patchTab(tab, { refine, page: 1 })
export const setSearchPage = (tab, page) => patchTab(tab, { page, scrollY: 0 })

// 스크롤은 화면에 그리는 값이 아니라서 다시 그리지 않고 값만 바꾼다
export function saveSearchScroll(tab, scrollY) {
  state = { ...state, tabs: { ...state.tabs, [tab]: { ...searchTab(tab), scrollY } } }
}

// 검색. 통합 검색은 공공 API 응답이 올 때마다 결과를 붙인다 (모두 끝날 때까지 기다리지 않음)
export async function runSearch(tab, text) {
  const run = (runs[tab] = (runs[tab] ?? 0) + 1)
  const isLatest = () => run === runs[tab]
  const start = { ...EMPTY_TAB, q: text, input: text }
  // 통합 검색은 검색어가 있어야 한다
  if (tab === 'all' && !text) return patchTab(tab, start)
  patchTab(tab, { ...start, loading: true })
  let data = null
  try {
    if (tab === 'all') {
      data = { query: text, hits: [], pending: true, sources: [] }
      const show = (patch) => {
        data = { ...data, ...patch }
        if (isLatest()) patchTab(tab, { data, loading: false })
      }
      await streamSearch(text, state.scope, (e) => {
        if (e.type === 'hits' && e.stage === 'api') show({ hits: [...data.hits, ...e.hits], sources: [...data.sources, e.source] })
        else if (e.type === 'hits') show({ hits: e.hits, stage: e.stage })
        else if (e.type === 'warning') show({ warning: [data.warning, e.message].filter(Boolean).join(' ') })
        else if (e.type === 'error') show({ warning: e.message })
      })
      show({ pending: false })
    } else {
      data = await searchDrugs(tab, text)
      if (isLatest()) patchTab(tab, { data, loading: false })
    }
  } catch (error) {
    // 통합 검색은 끊기기 전까지 받은 결과를 남긴다
    if (isLatest()) patchTab(tab, { data: data?.hits?.length ? { ...data, pending: false } : null, error, loading: false })
  }
  if (isLatest()) persist()
}

// 화면 주소: 탭과 검색어
export function searchUrl(tab, q) {
  return `${ROUTES.search}?${new URLSearchParams(q ? { tab, q } : { tab })}`
}

// 마지막 검색 화면 주소 (없으면 빈 검색 화면)
export const lastSearchUrl = () => searchUrl(state.active, searchTab(state.active).q)

export function clearSearch() {
  Object.keys(runs).forEach((tab) => runs[tab]++)
  set(EMPTY)
  persist()
}
