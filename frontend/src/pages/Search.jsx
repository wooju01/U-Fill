import { useEffect, useLayoutEffect, useState } from 'react'
import { useSearchParams } from 'react-router-dom'
import DrugCard from '../components/drug/DrugCard.jsx'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { searchDrugs, unifiedSearch } from '../api'
import { KIND_LABELS } from '../constants/drugs.js'
// 상세 화면에 갔다가 돌아왔을 때 결과·스크롤을 되살리기 위한 저장 (탭을 닫으면 사라짐)
import { loadSearchCache as loadCache, saveSearchCache } from '../hooks/searchCache.js'
import { buttonClass, inputClass } from '../styles/classes.js'

// 탭: 통합 검색(F06, 임베딩 의미 검색) / 사람 약(F02) / 동물용 약(F03) / 건강기능식품(F04)
const TABS = [['all', '통합 검색'], ...Object.entries(KIND_LABELS)]


export default function Search() {
  // 탭과 검색어는 주소(?tab=&q=)에 둔다 → 뒤로 가기·새로고침해도 유지
  const [params, setParams] = useSearchParams()
  const tab = params.get('tab') || 'all'
  const [q, setQ] = useState(params.get('q') || '')
  const [state, setState] = useState(() => {
    const c = loadCache()
    const same = c && c.tab === tab && c.q === (params.get('q') || '')
    return { data: same ? c.data : null, error: null, loading: false, scrollY: same ? c.scrollY : 0 }
  })

  async function run(nextTab = tab, query = q) {
    setParams(query.trim() ? { tab: nextTab, q: query.trim() } : { tab: nextTab }, { replace: true })
    // 통합 검색은 검색어가 있어야 한다
    if (nextTab === 'all' && !query.trim()) {
      setState({ data: null, error: null, loading: false })
      return
    }
    setState({ data: null, error: null, loading: true })
    try {
      const data = nextTab === 'all' ? await unifiedSearch(query.trim()) : await searchDrugs(nextTab, query.trim())
      setState({ data, error: null, loading: false })
      saveSearchCache({ tab: nextTab, q: query.trim(), data, scrollY: 0 })
    } catch (error) {
      setState({ data: null, error, loading: false })
    }
  }

  // 처음 열 때: 저장된 결과가 없고 주소에 검색어가 있으면 다시 검색
  useEffect(() => {
    if (!state.data && (params.get('q') || tab !== 'all')) run(tab, params.get('q') || '')
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // 저장된 결과로 돌아왔으면 스크롤 위치 복원
  useLayoutEffect(() => {
    if (state.scrollY) window.scrollTo(0, state.scrollY)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // 화면을 떠날 때 스크롤 위치 저장
  useEffect(() => {
    const save = () => {
      const c = loadCache()
      if (c) saveSearchCache({ ...c, scrollY: window.scrollY })
    }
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
            onClick={() => run(key)}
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
