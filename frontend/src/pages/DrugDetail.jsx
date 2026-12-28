import { Link, useParams } from 'react-router-dom'
import { useApi } from '../hooks/useApi.js'
import WarningBadge from '../components/common/WarningBadge.jsx'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import ComboTaboos from '../components/drug/ComboTaboos.jsx'
import MfdsLink from '../components/drug/MfdsLink.jsx'
import { getDrug, getFoodCautions } from '../api'
import { KIND_LABELS, PERMIT_UNLISTED, narcoticLabel } from '../constants/drugs.js'
import { lastSearchUrl } from '../hooks/searchCache.js'

// 검색 목록으로 돌아가기 (마지막 검색어·결과·스크롤 위치 그대로)
function BackToSearch() {
  return (
    <Link to={lastSearchUrl()} className="inline-flex items-center gap-1 rounded border border-slate-300 bg-white px-3 py-1.5 text-sm text-slate-700 hover:bg-slate-50">
      ← 검색 목록으로
    </Link>
  )
}

export default function DrugDetail() {
  const { kind, id } = useParams()
  const drug = useApi(() => getDrug(kind, id), [kind, id])
  const foods = useApi(() => getFoodCautions(id), [id])

  if (drug.loading) return <Loading />
  if (drug.error) return <div className="space-y-3"><BackToSearch /><ErrorMessage error={drug.error} /></div>
  const item = drug.data.item

  return (
    <div className="space-y-6">
      <BackToSearch />
      <div>
        <PageTitle feature={KIND_LABELS[kind]}>{item.product_name}</PageTitle>
        <p className="text-sm text-slate-500">
          {item.etc_otc}
          {narcoticLabel(item.narcotic_kind) && (
            <>
              {item.etc_otc && ' · '}
              <span className="font-semibold text-red-600">{narcoticLabel(item.narcotic_kind)}</span>
            </>
          )}
          {(item.etc_otc || narcoticLabel(item.narcotic_kind)) && ' · '}
          {[item.company_name, item.efficacy_group, kind === 'animal' ? null : `품목기준코드 ${item.item_code}`].filter(Boolean).join(' · ')}
          {item.ingredients.length > 0 && ` · 성분 ${item.ingredients.join(', ')}`}
        </p>
        <MfdsLink item={item} />
        {item.permit_status === PERMIT_UNLISTED && (
          <p className="mt-2 rounded border border-amber-200 bg-amber-50 p-2 text-sm text-amber-900">
            이 약은 2023년 동물용의약품 허가 목록에 없어 허가가 취소됐을 수 있습니다. 실제 취소 여부는 확인하지 못했으니 사용 전에 확인하세요.
          </p>
        )}
        {item.image_url && <img src={item.image_url} alt={item.product_name} className="mt-3 h-32 rounded" />}
      </div>

      <dl className="space-y-3">
        {item.sections.map((s, i) => (
          <div key={`${s.section_type}-${i}`} className="rounded-lg border border-slate-200 bg-white p-4">
            <dt className="font-semibold">{s.section_type}</dt>
            <dd className="mt-1 whitespace-pre-line text-sm text-slate-700">{s.body}</dd>
            <dd className="mt-1 text-xs text-slate-400">출처: {s.source}</dd>
          </div>
        ))}
      </dl>

      {kind === 'human' && <ComboTaboos id={id} />}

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
      <BackToSearch />
    </div>
  )
}
