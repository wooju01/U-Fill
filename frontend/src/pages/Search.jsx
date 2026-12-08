import { useState } from 'react'
import DrugCard from '../components/drug/DrugCard.jsx'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { searchDrugs, unifiedSearch } from '../api'
import { KIND_LABELS } from '../constants/drugs.js'
import { buttonClass, inputClass } from '../styles/classes.js'

// 탭: 사람 약(F02) / 동물용 약(F03) / 건강기능식품(F04) / 통합 검색(F06)
const TABS = [...Object.entries(KIND_LABELS), ['all', '통합 검색']]

export default function Search() {
  const [tab, setTab] = useState('human')
  const [q, setQ] = useState('')
  const [state, setState] = useState({ data: null, error: null, loading: false })

  async function run(nextTab = tab) {
    setState({ data: null, error: null, loading: true })
    try {
      const data = nextTab === 'all' ? await unifiedSearch(q || '예시') : await searchDrugs(nextTab, q)
      setState({ data, error: null, loading: false })
    } catch (error) {
      setState({ data: null, error, loading: false })
    }
  }

  return (
    <div>
      <PageTitle feature="F02·F03·F04·F06">약 검색</PageTitle>
      <div className="mb-3 flex gap-1 border-b border-slate-200">
        {TABS.map(([key, label]) => (
          <button
            key={key}
            onClick={() => { setTab(key); run(key) }}
            className={`px-3 py-2 text-sm ${tab === key ? 'border-b-2 border-emerald-600 font-semibold' : 'text-slate-500'}`}
          >
            {label}
          </button>
        ))}
      </div>
      <form onSubmit={(e) => { e.preventDefault(); run() }} className="mb-4 flex gap-2">
        <input className={`${inputClass} flex-1`} value={q} onChange={(e) => setQ(e.target.value)}
          placeholder={tab === 'all' ? '성분·증상·제품명 (예: 와파린)' : '제품명 (비우면 전체)'} />
        <button className={buttonClass}>검색</button>
      </form>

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
          {state.data.hits.map((h, i) => (
            <DrugCard key={i} drug={{ id: h.drug_id, kind: h.kind, product_name: h.product_name }}>
              <p className="mt-2 text-sm"><b>{h.section_type}</b> · {h.snippet}</p>
              <p className="text-xs text-slate-400">점수 {h.score} · 출처 {h.source}</p>
            </DrugCard>
          ))}
        </div>
      )}
    </div>
  )
}
