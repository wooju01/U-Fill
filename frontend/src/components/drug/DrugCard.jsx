import { Link } from 'react-router-dom'
import { ROUTES } from '../../constants/routes.js'

// 약 한 개 요약 카드 (검색 결과·목록용)
export default function DrugCard({ drug, children }) {
  return (
    <div className="rounded-lg border border-slate-200 bg-white p-4">
      <Link to={ROUTES.drugDetail(drug.kind, drug.id)} className="font-semibold text-slate-900 hover:underline">
        {drug.product_name}
      </Link>
      <p className="mt-1 text-sm text-slate-500">
        {drug.company_name} · 성분: {drug.ingredients?.join(', ') || '-'}
      </p>
      {children}
    </div>
  )
}
