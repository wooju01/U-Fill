import { useParams } from 'react-router-dom'
import { useApi } from '../hooks/useApi.js'
import WarningBadge from '../components/common/WarningBadge.jsx'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { getDrug, getFoodCautions } from '../api'
import { KIND_LABELS } from '../constants/drugs.js'

export default function DrugDetail() {
  const { kind, id } = useParams()
  const drug = useApi(() => getDrug(kind, id), [kind, id])
  const foods = useApi(() => getFoodCautions(id), [id])

  if (drug.loading) return <Loading />
  if (drug.error) return <ErrorMessage error={drug.error} />
  const item = drug.data.item

  return (
    <div className="space-y-6">
      <div>
        <PageTitle feature={KIND_LABELS[kind]}>{item.product_name}</PageTitle>
        <p className="text-sm text-slate-500">
          {item.company_name} · 품목기준코드 {item.item_code} · 성분 {item.ingredients.join(', ')}
        </p>
      </div>

      <dl className="space-y-3">
        {item.sections.map((s) => (
          <div key={s.section_type} className="rounded-lg border border-slate-200 bg-white p-4">
            <dt className="font-semibold">{s.section_type}</dt>
            <dd className="mt-1 text-sm text-slate-700">{s.body}</dd>
            <dd className="mt-1 text-xs text-slate-400">출처: {s.source}</dd>
          </div>
        ))}
      </dl>

      {/* F10 약·음식 주의 정보 (상세 하단) */}
      <section>
        <h2 className="mb-2 font-semibold">음식 관련 주의 <span className="text-xs text-slate-400">F10</span></h2>
        {foods.loading && <Loading />}
        <ErrorMessage error={foods.error} />
        {foods.data?.items.length === 0 && <p className="text-sm text-slate-500">등록된 음식 주의 정보가 없습니다.</p>}
        <ul className="space-y-2">
          {foods.data?.items.map((f) => (
            <li key={f.food} className="text-sm">
              <WarningBadge level="info">{f.food}</WarningBadge> {f.caution}
            </li>
          ))}
        </ul>
      </section>
    </div>
  )
}
