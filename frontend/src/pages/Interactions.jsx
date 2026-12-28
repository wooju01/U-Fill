import { useState } from 'react'
import { useApi } from '../hooks/useApi.js'
import InteractionWarnings from '../components/drug/InteractionWarnings.jsx'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { checkInteractions, searchDrugs } from '../api'
import { buttonClass } from '../styles/classes.js'

export default function Interactions() {
  const drugs = useApi(() => searchDrugs('human'))
  const [selected, setSelected] = useState([])
  const [state, setState] = useState({ data: null, error: null, loading: false })

  const toggle = (id) => setSelected((s) => (s.includes(id) ? s.filter((x) => x !== id) : [...s, id]))

  async function submit() {
    setState({ data: null, error: null, loading: true })
    try {
      setState({ data: await checkInteractions(selected), error: null, loading: false })
    } catch (error) {
      setState({ data: null, error, loading: false })
    }
  }

  const result = state.data
  return (
    <div className="space-y-4">
      <PageTitle>약 조합 확인</PageTitle>
      {drugs.loading && <Loading />}
      <div className="space-y-1 text-sm">
        {drugs.data?.items.map((d) => (
          // 이름과 성분을 한 덩어리 글로 둔다 — 따로 두면 휴대폰에서 이름이 한 글자씩 줄바꿈됨
          <label key={d.id} className="flex items-start gap-2">
            <input type="checkbox" className="mt-1 shrink-0" checked={selected.includes(d.id)} onChange={() => toggle(d.id)} />
            <span className="min-w-0">
              {d.product_name} <span className="text-slate-400">({d.ingredients.join(', ')})</span>
            </span>
          </label>
        ))}
      </div>
      <button className={buttonClass} disabled={selected.length < 2 || state.loading} onClick={submit}>
        조합 확인 ({selected.length}개 선택)
      </button>

      {state.loading && <Loading />}
      <ErrorMessage error={state.error} />
      {result && (
        <div className="space-y-3">
          <InteractionWarnings result={result} />
          <p className="rounded bg-slate-100 p-3 text-sm">{result.explanation}</p>
        </div>
      )}
    </div>
  )
}
