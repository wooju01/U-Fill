import { useEffect, useLayoutEffect, useRef } from 'react'
import { useNavigate, useSearchParams } from 'react-router-dom'
import ComboPanel, { ComboAddButton } from '../components/drug/ComboPanel.jsx'
import DrugCard from '../components/drug/DrugCard.jsx'
import { ErrorMessage, Loading } from '../components/common/Status.jsx'
import Icon from '../components/common/Icon.jsx'
import Pagination from '../components/common/Pagination.jsx'
import { KIND_LABELS } from '../constants/drugs.js'
// 검색 상태는 화면 밖에 둔다 (다른 메뉴·상세 화면에 갔다 와도 보던 그대로)
import {
  lastSearchUrl, runSearch, saveSearchScroll, searchTab, searchUrl,
  setSearchActive, setSearchInput, setSearchPage, setSearchRefine, setSearchScope, useSearchState,
} from '../hooks/searchCache.js'
import { refineResults } from '../utils/refineResults.js'

// 탭: 통합 검색(F06, 공공 API 실시간) / 사람 약(F02) / 동물용 약(F03). 건강기능식품(F04) 탭은 뺐다
const TABS = [['all', '통합 검색'], ['human', KIND_LABELS.human], ['animal', KIND_LABELS.animal]]
// 통합 검색에서 고르는 대상 (공공 API 실시간 조회: 사람 약 허가정보 → 없으면 e약은요·DUR, 동물용 약 검역본부)
const SCOPES = [['human', '사람 약'], ['animal', '동물용 약']]
// 한 페이지에 보여줄 결과 수
const PAGE_SIZE = 10
// 서버가 한 번에 주는 최대 결과 수 (통합 검색 api/search.js의 topK, 사람 약·동물용 약 백엔드 LIST_LIMIT)
const MAX_RESULTS = { all: 50, human: 300, animal: 300 }

// 목록에서 page(1부터)에 해당하는 10개
function pageOf(list, page = 1) {
  return list.slice((page - 1) * PAGE_SIZE, page * PAGE_SIZE)
}

// 결과 수와 '결과 안에서 찾기' 칸. 받아 둔 결과 전체(모든 쪽)에서 좁히고 API는 부르지 않는다
function ResultHeader({ total, shown, refine, onRefine, max }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-2 px-1">
      <p className="text-sm text-slate-500" aria-live="polite">
        검색 결과 <b className="font-semibold text-slate-800">{total}</b>건
        {refine.trim() && <> 중 <b className="font-semibold text-slate-800">{shown}</b>건</>}
      </p>
      <div className="relative w-full sm:w-64">
        <input value={refine} onChange={(e) => onRefine(e.target.value)} aria-label="결과 안에서 찾기" placeholder="결과 안에서 찾기"
          className="w-full rounded-full bg-panel py-1.5 pl-4 pr-8 text-sm text-slate-800 outline-none ring-1 ring-slate-200 placeholder:text-slate-400 focus:ring-slate-400" />
        {refine && (
          <button type="button" aria-label="결과 안에서 찾기 지우기" title="지우기" onClick={() => onRefine('')}
            className="absolute right-1.5 top-1/2 flex h-6 w-6 -translate-y-1/2 items-center justify-center rounded-full text-slate-400 hover:bg-bubble hover:text-slate-600">
            ✕
          </button>
        )}
      </div>
      {/* 다 받지 못한 결과에서 좁히면 빠진 약이 있을 수 있다 */}
      {refine.trim() && total >= max && (
        <p className="w-full text-xs text-slate-500">처음 검색 결과가 많아 {max}건까지만 가져왔고, 그 안에서만 찾았어요. 찾는 약이 없으면 위 검색창에서 더 자세한 이름으로 검색해 보세요.</p>
      )}
    </div>
  )
}

export default function Search() {
  // 탭과 검색어는 주소(?tab=&q=)에도 둔다 → 뒤로 가기·주소 공유가 되게
  const [params] = useSearchParams()
  const navigate = useNavigate()
  const { active, scope } = useSearchState()
  const urlTab = params.get('tab')
  const urlQ = params.get('q') || ''
  // 메뉴에서 오면 주소에 아무것도 없다 → 마지막으로 보던 탭·검색어로
  const fromMenu = !urlTab && !urlQ
  // 없는 탭(예전 주소의 건강기능식품 등)이면 통합 검색으로
  const tab = fromMenu ? active : TABS.some(([key]) => key === urlTab) ? urlTab : 'all'
  const state = searchTab(tab)
  const q = state.input
  // 결과 안에서 찾기: 쪽을 나누기 전에 전체 결과를 좁힌다
  const results = (tab === 'all' ? state.data?.hits : state.data?.items) ?? []
  const refined = refineResults(results, state.refine)
  const resultHeader = results.length > 0 && (
    <ResultHeader total={results.length} shown={refined.length} max={MAX_RESULTS[tab]} refine={state.refine} onRefine={(text) => setSearchRefine(tab, text)} />
  )
  const noRefined = results.length > 0 && refined.length === 0 && (
    <p className="rounded-3xl bg-bubble px-5 py-8 text-center text-sm text-slate-500">이 결과 안에는 ‘{state.refine.trim()}’에 맞는 약이 없어요.</p>
  )
  // 검색어 입력란 (X 버튼으로 지운 뒤 다시 입력할 수 있게 포커스)
  const inputRef = useRef(null)

  // 검색: 엔터나 검색 버튼을 눌렀을 때만 API를 부른다
  function run() {
    const text = q.trim()
    navigate(searchUrl(tab, text), { replace: true })
    runSearch(tab, text)
  }

  // 페이지 넘기기: 받아 둔 결과만 나눠 보여주므로 API를 부르지 않는다
  function goPage(page) {
    setSearchPage(tab, page)
    window.scrollTo(0, 0)
  }

  // 탭 바꾸기: API를 부르지 않고 그 탭에서 마지막으로 불러온 검색어·결과를 보여준다
  function switchTab(nextTab) {
    if (nextTab !== tab) navigate(searchUrl(nextTab, searchTab(nextTab).q), { replace: true })
  }

  // 메뉴에서 왔으면 주소를 보던 검색으로 채운다. 화면을 보는 중에 메뉴를 또 눌러도 그대로 둔다
  useEffect(() => {
    if (fromMenu) navigate(lastSearchUrl(), { replace: true })
    else setSearchActive(tab)
  }, [fromMenu, tab, navigate])

  // 주소의 검색어가 기억한 검색과 다르거나(공유 링크 등) 결과가 없으면(검색 중 새로고침) 한 번 검색
  useEffect(() => {
    const t = searchTab(tab)
    if (urlQ && (urlQ !== t.q || (!t.data && !t.loading && !t.error))) runSearch(tab, urlQ)
  }, [tab, urlQ])

  // 탭별 스크롤: 열 때 보던 위치로 되돌리고, 보는 동안 기억한다.
  // 화면을 떠날 때 줄어든 스크롤이 저장되지 않게 그리기 전에(layout effect) 끊는다
  useLayoutEffect(() => {
    window.scrollTo(0, searchTab(tab).scrollY)
    const save = () => saveSearchScroll(tab, window.scrollY)
    window.addEventListener('scroll', save, { passive: true })
    return () => window.removeEventListener('scroll', save)
  }, [tab])

  return (
    <div className="md:grid md:grid-cols-[minmax(0,1fr)_20rem] md:items-start md:gap-6">
      <div className="min-w-0">
        <h1 className="text-2xl font-semibold tracking-tight text-slate-900">약 검색</h1>
        <p className="mt-1 text-sm text-slate-500">제품명·성분·증상으로 찾아보세요.</p>

        <div className="mt-5 flex flex-wrap items-center justify-between gap-2">
          {/* 탭: 둥근 막대 안에서 고른 것만 떠 보이게 */}
          <div className="inline-flex rounded-full bg-bubble p-1" role="tablist" aria-label="검색 종류">
            {TABS.map(([key, label]) => (
              <button
                key={key}
                role="tab"
                aria-selected={tab === key}
                onClick={() => switchTab(key)}
                className={`rounded-full px-4 py-1.5 text-sm transition-colors ${tab === key ? 'bg-panel font-semibold text-slate-900 shadow-sm' : 'text-slate-500 hover:text-slate-800'}`}
              >
                {label}
              </button>
            ))}
          </div>
          {tab === 'all' && (
            <div className="flex gap-1.5" role="radiogroup" aria-label="검색 대상">
              {SCOPES.map(([key, label]) => (
                <button key={key} type="button" role="radio" aria-checked={scope === key} onClick={() => setSearchScope(key)}
                  className={`rounded-full border px-3 py-1 text-[13px] transition-colors ${scope === key ? 'border-slate-300 bg-bubble font-medium text-slate-900' : 'border-slate-200 text-slate-500 hover:text-slate-800'}`}>
                  {label}
                </button>
              ))}
            </div>
          )}
        </div>

        <form onSubmit={(e) => { e.preventDefault(); run() }}
          className="mt-3 mb-5 flex items-center gap-2 rounded-[28px] bg-panel py-1.5 pl-4 pr-1.5 ring-1 ring-slate-200 focus-within:ring-slate-400">
          <span className="text-slate-400"><Icon name="search" /></span>
          <div className="relative min-w-0 flex-1">
            <input ref={inputRef} className="w-full bg-transparent py-2 pr-8 text-[15px] text-slate-800 outline-none placeholder:text-slate-400" value={q} onChange={(e) => setSearchInput(tab, e.target.value)}
              aria-label="검색어"
              placeholder={tab !== 'all' ? '제품명 (비우면 전체)' : scope === 'animal' ? '제품명·성분 ·약 종류 (예: 고양이 백신, 멜록시캄, 항생제)' : '증상·궁금한 점·제품명 (예: 속이 더부룩할 때, 타이레놀 부작용)'} />
            {/* 검색어 지우기: 입력란만 비우고 결과·검색은 그대로 (검색은 엔터·버튼에서만) */}
            {q && (
              <button type="button" aria-label="검색어 지우기" title="검색어 지우기"
                onClick={() => { setSearchInput(tab, ''); inputRef.current?.focus() }}
                className="absolute right-1 top-1/2 flex h-6 w-6 -translate-y-1/2 items-center justify-center rounded-full text-slate-400 hover:bg-bubble hover:text-slate-600">
                ✕
              </button>
            )}
          </div>
          <button className="shrink-0 rounded-full bg-bubble px-5 py-2.5 text-sm font-medium text-slate-700 transition-colors hover:bg-slate-200 hover:text-slate-900">검색</button>
        </form>
        {tab === 'all' && !state.data && !state.loading && (
          <p className="rounded-3xl bg-bubble px-5 py-4 text-sm leading-6 text-slate-600">
            {scope === 'animal'
              ? '제품명은 농림축산검역본부 허가 현황 API에서 실시간으로 찾고, 여러 낱말로 검색하면 제품명·성분에 그 말이 적힌 약을 보여줍니다. 효능 자료가 없어 병 이름으로는 찾기 어렵습니다.'
              : '제품명은 식약처 의약품 제품 허가정보·e약은요·DUR API에서 실시간으로 찾고, 효능·주의사항 문장에서 의미가 가까운 내용도 함께 보여줍니다. 검색어를 문장으로 써도 됩니다.'}
          </p>
        )}

        {tab !== 'all' && !state.data && !state.loading && !state.error && (
          <p className="rounded-3xl bg-bubble px-5 py-4 text-sm leading-6 text-slate-600">제품명을 넣고 검색하세요. 비우고 검색하면 전체 목록을 보여줍니다.</p>
        )}

        {state.loading && <Loading />}
        <ErrorMessage error={state.error} />
        {state.data && tab !== 'all' && (
          <div className="space-y-3">
            {resultHeader || <p className="px-1 text-sm text-slate-500">검색 결과 <b className="font-semibold text-slate-800">0</b>건</p>}
            {noRefined}
            {pageOf(refined, state.page).map((d) => <DrugCard key={d.id} drug={d} action={<ComboAddButton drug={d} />} />)}
            <Pagination page={state.page ?? 1} total={refined.length} pageSize={PAGE_SIZE} onChange={goPage} />
          </div>
        )}
        {state.data && tab === 'all' && (
          <div className="space-y-3">
            {state.data.pending && (
              <p className="flex items-center gap-2 px-1 text-sm text-slate-500">
                <span className="h-2 w-2 animate-pulse rounded-full bg-emerald-400" />
                {state.data.stage === 'word' ? '뜻이 가까운 약을 더 찾는 중…' : '공공 API에서 더 찾는 중…'}{state.data.sources.length > 0 && ` (받음: ${state.data.sources.join(', ')})`}
              </p>
            )}
            {state.data.warning && <p className="rounded-2xl bg-amber-50 px-4 py-2.5 text-sm text-amber-800">{state.data.warning}</p>}
            {!state.data.pending && state.data.hits.length === 0 && <p className="rounded-3xl bg-bubble px-5 py-8 text-center text-sm text-slate-500">검색 결과가 없습니다.</p>}
            {resultHeader}
            {noRefined}
            {pageOf(refined, state.page).map((h) => (
              <DrugCard key={`${h.drug_id}-${h.section_type}`} drug={{ id: h.drug_id, kind: h.kind, product_name: h.product_name, permit_status: h.permit_status }}
                action={<ComboAddButton drug={{ id: h.drug_id, kind: h.kind, product_name: h.product_name }} />}>
                <p className="mt-2.5 text-sm leading-6 text-slate-700">
                  <span className="mr-1.5 rounded-full bg-bubble px-2 py-0.5 text-xs font-medium text-slate-600">{h.section_type}</span>
                  {h.snippet}
                </p>
                <p className="mt-2 text-xs text-slate-400">
                  {h.match === 'name' ? '제품명 일치' : h.match === 'word' ? (h.kind === 'animal' ? '제품명·성분에 적힌 말' : '효능에 적힌 말') : `내용 유사도 ${Math.round(h.score * 100)}%`} · 출처 {h.source}
                </p>
              </DrugCard>
            ))}
            <Pagination page={state.page ?? 1} total={refined.length} pageSize={PAGE_SIZE} onChange={goPage} />
          </div>
        )}
      </div>
      <ComboPanel />
    </div>
  )
}
