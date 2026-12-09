import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useSearchParams } from 'react-router-dom'
import DrugCard from '../components/drug/DrugCard.jsx'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { searchDrugs, unifiedSearch } from '../api'
import { KIND_LABELS } from '../constants/drugs.js'
// 상세 화면에 갔다가 돌아오거나 탭을 오갈 때 탭별 결과·스크롤을 되살리기 위한 저장 (브라우저 탭을 닫으면 사라짐)
import { loadSearchCache, saveTabCache } from '../hooks/searchCache.js'
import { buttonClass, inputClass } from '../styles/classes.js'

// 탭: 통합 검색(F06, 임베딩 의미 검색) / 사람 약(F02) / 동물용 약(F03) / 건강기능식품(F04)
const TABS = [['all', '통합 검색'], ...Object.entries(KIND_LABELS)]


// 탭에 저장된 결과로 화면 상태를 만든다
function stateFromCache(tab) {
  const t = loadSearchCache().tabs[tab]
  return { data: t?.data ?? null, error: null, loading: false, scrollY: t?.scrollY ?? 0 }
}

export default function Search() {
  // 탭과 검색어는 주소(?tab=&q=)에 둔다 → 뒤로 가기·새로고침해도 유지
  const [params, setParams] = useSearchParams()
  const tab = params.get('tab') || 'all'
  const [q, setQ] = useState(params.get('q') || '')
  // 스크롤 저장이 지금 보고 있는 탭을 알 수 있게
  const tabRef = useRef(tab)
  tabRef.current = tab
  const [state, setState] = useState(() => {
    const t = loadSearchCache().tabs[tab]
    const same = t && t.q === (params.get('q') || '')
    return same ? stateFromCache(tab) : { data: null, error: null, loading: false, scrollY: 0 }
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
    setState({ data: null, error: null, loading: true })
    try {
      const data = nextTab === 'all' ? await unifiedSearch(text) : await searchDrugs(nextTab, text)
      setState({ data, error: null, loading: false })
      saveTabCache(nextTab, { q: text, data, scrollY: 0 })
    } catch (error) {
      setState({ data: null, error, loading: false })
    }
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
    <div>
      <PageTitle feature="F02·F03·F04·F06">약 검색</PageTitle>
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
      <form onSubmit={(e) => { e.preventDefault(); run() }} className="mb-4 flex gap-2">
        <input className={`${inputClass} flex-1`} value={q} onChange={(e) => setQ(e.target.value)}
          placeholder={tab === 'all' ? '증상·궁금한 점·제품명 (예: 속이 더부룩할 때, 타이레놀 부작용)' : '제품명 (비우면 전체)'} />
        <button className={buttonClass}>검색</button>
      </form>
      {tab === 'all' && !state.data && !state.loading && (
        <p className="text-sm text-slate-500">
          식약처 e약은요 정보를 문장 단위로 나눠 의미가 가까운 내용을 찾습니다. 검색어를 문장으로 써도 됩니다.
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
          {state.data.items.map((d) => <DrugCard key={d.id} drug={d} />)}
        </div>
      )}
      {state.data && tab === 'all' && (
        <div className="space-y-2">
          <p className="rounded bg-slate-100 p-3 text-sm">{state.data.answer}</p>
          {state.data.hits.length === 0 && <p className="text-sm text-slate-500">검색 결과가 없습니다.</p>}
          {state.data.hits.map((h) => (
            <DrugCard key={`${h.drug_id}-${h.section_type}`} drug={{ id: h.drug_id, kind: h.kind, product_name: h.product_name }}>
              <p className="mt-2 text-sm">
                <span className="mr-1 rounded bg-emerald-50 px-1.5 py-0.5 text-xs font-semibold text-emerald-700">{h.section_type}</span>
                {h.snippet}
              </p>
              <p className="mt-1 text-xs text-slate-400">
                {h.match === 'name' ? '제품명 일치' : `내용 유사도 ${Math.round(h.score * 100)}%`} · 출처 {h.source}
              </p>
            </DrugCard>
          ))}
        </div>
      )}
    </div>
  )
}
