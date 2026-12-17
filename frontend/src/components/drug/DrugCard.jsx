import { Link } from 'react-router-dom'
import { PERMIT_UNLISTED, PERMIT_UNLISTED_LABEL } from '../../constants/drugs.js'
import { ROUTES } from '../../constants/routes.js'

// 약 한 개 요약 카드 (검색 결과·목록용). action은 카드 오른쪽 버튼 자리
export default function DrugCard({ drug, action, children }) {
  return (
    <div className="flex gap-3 rounded-lg border border-slate-200 bg-white p-4">
      {drug.image_url && (
        <img src={drug.image_url} alt="" loading="lazy" className="h-14 w-20 shrink-0 rounded object-cover" />
      )}
      <div className="min-w-0 flex-1">
        <Link to={ROUTES.drugDetail(drug.kind, drug.id)} className="break-words font-semibold text-slate-900 hover:underline">
          {drug.product_name}
        </Link>
        {drug.etc_otc && (
          <span className={`ml-2 rounded px-1.5 py-0.5 text-xs ${drug.etc_otc === '전문의약품' ? 'bg-rose-50 text-rose-700' : 'bg-sky-50 text-sky-700'}`}>
            {drug.etc_otc}
          </span>
        )}
        {drug.permit_status === PERMIT_UNLISTED && (
          <span className="ml-2 rounded bg-amber-50 px-1.5 py-0.5 text-xs text-amber-800">{PERMIT_UNLISTED_LABEL}</span>
        )}
        <p className="mt-1 text-sm text-slate-500">
          {[drug.company_name, drug.efficacy_group, drug.ingredients?.length ? `성분: ${drug.ingredients.join(', ')}` : null]
            .filter(Boolean)
            .join(' · ')}
        </p>
        {children}
      </div>
      {action && <div className="shrink-0">{action}</div>}
    </div>
  )
}
