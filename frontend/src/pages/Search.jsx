import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useSearchParams } from 'react-router-dom'
import ComboPanel, { ComboAddButton } from '../components/drug/ComboPanel.jsx'
import DrugCard from '../components/drug/DrugCard.jsx'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import Pagination from '../components/common/Pagination.jsx'
import { searchDrugs, streamSearch } from '../api'
import { KIND_LABELS } from '../constants/drugs.js'
// 상세 화면에 갔다가 돌아오거나 탭을 오갈 때 탭별 결과·스크롤을 되살리기 위한 저장 (브라우저 탭을 닫으면 사라짐)
import { loadSearchCache, saveTabCache } from '../hooks/searchCache.js'
import { buttonClass, inputClass } from '../styles/classes.js'

// 탭: 통합 검색(F06, 공공 API 실시간) / 사람 약(F02) / 동물용 약(F03). 건강기능식품(F04) 탭은 뺐다
const TABS = [['all', '통합 검색'], ['human', KIND_LABELS.human], ['animal', KIND_LABELS.animal]]
// 통합 검색에서 고르는 대상 (공공 API 실시간 조회: 사람 약 허가정보 → 없으면 e약은요·DUR, 동물용 약 검역본부)
const SCOPES = [['human', '사람 약'], ['animal', '동물용 약']]
// 한 페이지에 보여줄 결과 수
const PAGE_SIZE = 10


// 탭에 저장된 결과로 화면 상태를 만든다
function stateFromCache(tab) {
  const t = loadSearchCache().tabs[tab]
  return { data: t?.data ?? null, error: null, loading: false, scrollY: t?.scrollY ?? 0, page: t?.page ?? 1 }
}

// 목록에서 page(1부터)에 해당하는 10개
function pageOf(list, page = 1) {
  return list.slice((page - 1) * PAGE_SIZE, page * PAGE_SIZE)
}

export default function Search() {
  // 탭과 검색어는 주소(?tab=&q=)에 둔다 → 뒤로 가기·새로고침해도 유지
  const [params, setParams] = useSearchParams()
  // 없는 탭(예전 주소의 건강기능식품 등)이면 통합 검색으로
  const tab = TABS.some(([key]) => key === params.get('tab')) ? params.get('tab') : 'all'
  const [q, setQ] = useState(params.get('q') || '')
  // 통합 검색 대상 (사람/동물). 바꿔도 바로 검색하지 않고 다음 검색에 쓴다
  const [scope, setScope] = useState(() => loadSearchCache().tabs.all?.scope || 'human')
  // 스크롤 저장이 지금 보고 있는 탭을 알 수 있게
  const tabRef = useRef(tab)
  // 가장 최근 검색 번호 (늦게 온 예전 검색 결과가 화면을 덮지 않게)
  const runIdRef = useRef(0)
  // 검색어 입력란 (X 버튼으로 지운 뒤 다시 입력할 수 있게 포커스)
  const inputRef = useRef(null)
  tabRef.current = tab
  const [state, setState] = useState(() => {
    const t = loadSearchCache().tabs[tab]
    const same = t && t.q === (params.get('q') || '')
    return same ? stateFromCache(tab) : { data: null, error: null, loading: false, scrollY: 0, page: 1 }
  })

  function setUrl(nextTab, query) {
    setParams(query ? { tab: nextTab, q: query } : { tab: nextTab }, { replace: true })
  }

  // 검색: 엔터나 검색 버튼을 눌렀을 때만 API를 부른다
  async function run(nextTab = tab, query = q) {
    const text = query.trim()
    setUrl(nextTab, text)
    // 통합 검색은 검색어가 있어야 한다
    if (nextTab === 'all' && !text) {
      setState({ data: null, error: null, loading: false })
      saveTabCache(nextTab, { q: '', data: null, scrollY: 0 })
      return
    }
    const runId = ++runIdRef.current
    setState({ data: null, error: null, loading: true })
    if (nextTab === 'all') return runStream(text, runId)
    try {
      const data = await searchDrugs(nextTab, text)
      if (runId !== runIdRef.current) return
      setState({ data, error: null, loading: false, page: 1 })
      saveTabCache(nextTab, { q: text, data, scrollY: 0, page: 1 })
    } catch (error) {
      if (runId === runIdRef.current) setState({ data: null, error, loading: false })
    }
  }

  // 통합 검색: 공공 API 응답이 올 때마다 결과를 붙여 보여준다 (모두 끝날 때까지 기다리지 않음)
  async function runStream(text, runId) {
    let data = { query: text, answer: '', hits: [], pending: true, sources: [] }
    // 다른 검색을 시작했거나 다른 탭으로 갔으면 화면은 건드리지 않는다 (결과 저장은 계속)
    const show = (patch) => {
      data = { ...data, ...patch }
      if (runId === runIdRef.current && tabRef.current === 'all') setState((s) => ({ ...s, data, loading: false }))
    }
    try {
      await streamSearch(text, scope, (e) => {
        if (e.type === 'hits' && e.stage === 'api') show({ hits: [...data.hits, ...e.hits], sources: [...data.sources, e.source] })
        else if (e.type === 'hits') show({ hits: e.hits })
        else if (e.type === 'answer') show({ answer: e.answer })
        else if (e.type === 'warning') show({ warning: [data.warning, e.message].filter(Boolean).join(' ') })
        else if (e.type === 'error') show({ warning: e.message })
      })
      show({ pending: false })
      if (runId === runIdRef.current) saveTabCache('all', { q: text, data, scrollY: 0, page: 1, scope }, tabRef.current === 'all')
    } catch (error) {
      if (runId === runIdRef.current) setState({ data: data.hits.length ? { ...data, pending: false } : null, error, loading: false })
    }
  }

  // 페이지 넘기기: 받아 둔 결과만 나눠 보여주므로 API를 부르지 않는다
  function goPage(page) {
    setState((s) => ({ ...s, page }))
    saveTabCache(tab, { page, scrollY: 0 }, false)
    window.scrollTo(0, 0)
  }

  // 탭 바꾸기: API를 부르지 않고 그 탭에서 마지막으로 불러온 검색어·결과를 보여준다
  function switchTab(nextTab) {
    if (nextTab === tab) return
    saveTabCache(tab, { scrollY: window.scrollY }, false)
    tabRef.current = nextTab
    const t = loadSearchCache().tabs[nextTab]
    setQ(t?.q ?? '')
    setUrl(nextTab, t?.q ?? '')
    saveTabCache(nextTab, {})
    const next = stateFromCache(nextTab)
    setState(next)
    requestAnimationFrame(() => window.scrollTo(0, next.scrollY))
  }

  // 처음 열 때: 저장된 결과가 없고 주소에 검색어가 있으면(공유 링크 등) 한 번 검색
  useEffect(() => {
    if (!state.data && params.get('q')) run(tab, params.get('q'))
    else saveTabCache(tab, {})
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // 저장된 결과로 돌아왔으면 스크롤 위치 복원
  useLayoutEffect(() => {
    if (state.scrollY) window.scrollTo(0, state.scrollY)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // 스크롤 위치를 지금 보고 있는 탭에 저장 (탭 전환 직후에도 맞는 탭에 저장되게 ref로 읽는다)
  useEffect(() => {
    const save = () => saveTabCache(tabRef.current, { scrollY: window.scrollY }, false)
    window.addEventListener('scroll', save, { passive: true })
    return () => window.removeEventListener('scroll', save)
  }, [])

  return (
    <div className="md:grid md:grid-cols-[minmax(0,1fr)_20rem] md:items-start md:gap-6">
      <div className="min-w-0">
        <PageTitle>약 검색</PageTitle>
        <div className="mb-3 flex gap-1 border-b border-slate-200">
          {TABS.map(([key, label]) => (
            <button
              key={key}
              onClick={() => switchTab(key)}
              className={`px-3 py-2 text-sm ${tab === key ? 'border-b-2 border-emerald-600 font-semibold' : 'text-slate-500'}`}
            >
              {label}
            </button>
          ))}
        </div>
        {tab === 'all' && (
          <div className="mb-2 flex gap-4 text-sm" role="radiogroup" aria-label="검색 대상">
            {SCOPES.map(([key, label]) => (
              <label key={key} className="flex cursor-pointer items-center gap-1">
                <input type="radio" name="scope" value={key} checked={scope === key}
                  onChange={() => { setScope(key); saveTabCache('all', { scope: key }) }} />
                {label}
              </label>
            ))}
          </div>
        )}
        <form onSubmit={(e) => { e.preventDefault(); run() }} className="mb-4 flex gap-2">
          <div className="relative flex-1">
            <input ref={inputRef} className={`${inputClass} w-full pr-9`} value={q} onChange={(e) => setQ(e.target.value)}
              placeholder={tab === 'all' ? '증상·궁금한 점·제품명 (예: 속이 더부룩할 때, 타이레놀 부작용)' : '제품명 (비우면 전체)'} />
            {/* 검색어 지우기: 입력란만 비우고 결과·검색은 그대로 (검색은 엔터·버튼에서만) */}
            {q && (
              <button type="button" aria-label="검색어 지우기" title="검색어 지우기"
                onClick={() => { setQ(''); inputRef.current?.focus() }}
                className="absolute right-2 top-1/2 flex h-6 w-6 -translate-y-1/2 items-center justify-center rounded-full text-slate-400 hover:bg-slate-100 hover:text-slate-600">
                ✕
              </button>
            )}
          </div>
          <button className={buttonClass}>검색</button>
        </form>
        {tab === 'all' && !state.data && !state.loading && (
          <p className="text-sm text-slate-500">
            {scope === 'animal'
              ? '제품명은 농림축산검역본부 허가 현황 API에서 실시간으로 찾고, 성분·허가 정보에서 의미가 가까운 약도 함께 보여줍니다.'
              : '제품명은 식약처 의약품 제품 허가정보·e약은요·DUR API에서 실시간으로 찾고, 효능·주의사항 문장에서 의미가 가까운 내용도 함께 보여줍니다. 검색어를 문장으로 써도 됩니다.'}
          </p>
        )}

        {tab !== 'all' && !state.data && !state.loading && !state.error && (
          <p className="text-sm text-slate-500">제품명을 넣고 검색하세요. 비우고 검색하면 전체 목록을 보여줍니다.</p>
        )}

        {state.loading && <Loading />}
        <ErrorMessage error={state.error} />
        {state.data && tab !== 'all' && (
          <div className="space-y-2">
            <p className="text-sm text-slate-500">{state.data.total}건</p>
            {pageOf(state.data.items, state.page).map((d) => <DrugCard key={d.id} drug={d} action={<ComboAddButton drug={d} />} />)}
            <Pagination page={state.page ?? 1} total={state.data.items.length} pageSize={PAGE_SIZE} onChange={goPage} />
          </div>
        )}
        {state.data && tab === 'all' && (
          <div className="space-y-2">
            {state.data.answer && <p className="rounded bg-slate-100 p-3 text-sm">{state.data.answer}</p>}
            {state.data.pending && (
              <p className="text-sm text-emerald-700">
                공공 API에서 더 찾는 중…{state.data.sources.length > 0 && ` (받음: ${state.data.sources.join(', ')})`}
              </p>
            )}
            {state.data.warning && <p className="text-sm text-amber-700">{state.data.warning}</p>}
            {!state.data.pending && state.data.hits.length === 0 && <p className="text-sm text-slate-500">검색 결과가 없습니다.</p>}
            {state.data.hits.length > 0 && <p className="text-sm text-slate-500">{state.data.hits.length}건</p>}
            {pageOf(state.data.hits, state.page).map((h) => (
              <DrugCard key={`${h.drug_id}-${h.section_type}`} drug={{ id: h.drug_id, kind: h.kind, product_name: h.product_name, permit_status: h.permit_status }}
                action={<ComboAddButton drug={{ id: h.drug_id, kind: h.kind, product_name: h.product_name }} />}>
                <p className="mt-2 text-sm">
                  <span className="mr-1 rounded bg-emerald-50 px-1.5 py-0.5 text-xs font-semibold text-emerald-700">{h.section_type}</span>
                  {h.snippet}
                </p>
                <p className="mt-1 text-xs text-slate-400">
                  {h.match === 'name' ? '제품명 일치' : `내용 유사도 ${Math.round(h.score * 100)}%`} · 출처 {h.source}
                </p>
              </DrugCard>
            ))}
            <Pagination page={state.page ?? 1} total={state.data.hits.length} pageSize={PAGE_SIZE} onChange={goPage} />
          </div>
        )}
      </div>
      <ComboPanel />
    </div>
  )
}
