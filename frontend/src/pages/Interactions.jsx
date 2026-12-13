import { useState } from 'react'
import { useApi } from '../hooks/useApi.js'
import WarningBadge from '../components/common/WarningBadge.jsx'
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
          <label key={d.id} className="flex items-center gap-2">
            <input type="checkbox" checked={selected.includes(d.id)} onChange={() => toggle(d.id)} />
            {d.product_name} <span className="text-slate-400">({d.ingredients.join(', ')})</span>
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
          {result.contraindications.map((c, i) => (
            <div key={`c${i}`} className="rounded-lg border border-red-200 bg-white p-4 text-sm">
              <WarningBadge level="danger">병용금기</WarningBadge>
              <p className="mt-1 font-semibold">{c.drug_a} + {c.drug_b}</p>
              <p>{c.ingredient_a} · {c.ingredient_b} — {c.description}</p>
            </div>
          ))}
          {(result.same_ingredients ?? []).map((s, i) => (
            <div key={`s${i}`} className="rounded-lg border border-red-200 bg-white p-4 text-sm">
              <WarningBadge level="danger">같은 성분 중복 · {s.ingredient}</WarningBadge>
              <p className="mt-1 font-semibold">{s.drugs.join(', ')}</p>
              <p>{s.description}</p>
            </div>
          ))}
          {result.duplicates.map((d, i) => (
            <div key={`d${i}`} className="rounded-lg border border-amber-200 bg-white p-4 text-sm">
              <WarningBadge>효능군 중복 · {d.efficacy_group}</WarningBadge>
              <p className="mt-1 font-semibold">{d.drugs.join(', ')}</p>
              <p>{d.description}</p>
            </div>
          ))}
          <p className="rounded bg-slate-100 p-3 text-sm">{result.explanation}</p>
        </div>
      )}
    </div>
  )
}
