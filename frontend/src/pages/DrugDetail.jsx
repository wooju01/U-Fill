import { Link, useParams } from 'react-router-dom'
import { useState } from 'react'
import { useApi } from '../hooks/useApi.js'
import WarningBadge from '../components/common/WarningBadge.jsx'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { getComboTaboos, getDrug, getFoodCautions } from '../api'
import { KIND_LABELS, PERMIT_UNLISTED } from '../constants/drugs.js'
import { lastSearchUrl } from '../hooks/searchCache.js'

// 검색 목록으로 돌아가기 (마지막 검색어·결과·스크롤 위치 그대로)
function BackToSearch() {
  return (
    <Link to={lastSearchUrl()} className="inline-flex items-center gap-1 rounded border border-slate-300 bg-white px-3 py-1.5 text-sm text-slate-700 hover:bg-slate-50">
      ← 검색 목록으로
    </Link>
  )
}

// 이 성분이 든 제품은 처음 몇 개만 보여 주고 나머지는 '외 N개'
const PRODUCT_PREVIEW = 3

// 병용금기: 이 약과 함께 먹으면 안 되는 성분 (사람 약만, 식약처 DUR 실시간 조회)
function ComboTaboos({ id }) {
  const res = useApi(() => getComboTaboos(id), [id])
  const [open, setOpen] = useState({})
  const data = res.data
  return (
    <section className="rounded-lg border border-red-200 bg-white p-4">
      <h2 className="font-semibold">병용금기 <span className="text-sm font-normal text-slate-500">함께 먹으면 안 되는 성분</span></h2>
      {res.loading && <p className="mt-2 text-sm text-slate-500">식약처 DUR에서 찾는 중… (공공 API가 느리면 수십 초 걸릴 수 있어요)</p>}
      <ErrorMessage error={res.error} />
      {data && data.items.length === 0 && <p className="mt-2 text-sm text-slate-500">등록된 병용금기 정보가 없습니다.</p>}
      {data && data.items.length > 0 && (
        <>
          <p className="mt-1 text-sm text-slate-600">아래 성분이 든 약과 함께 먹지 마세요. 먹고 있다면 의사·약사에게 알리세요.</p>
          <ul className="mt-3 divide-y divide-slate-100">
            {data.items.map((t) => {
              const key = `${t.ingredient}-${t.reason}`
              const shown = open[key] ? t.products : t.products.slice(0, PRODUCT_PREVIEW)
              const rest = t.products.length - shown.length
              return (
                <li key={key} className="py-2 text-sm">
                  <div>
                    <WarningBadge level="danger">{t.ingredient}</WarningBadge>
                    {t.ingredient_en && <span className="ml-1 text-xs text-slate-400">{t.ingredient_en}</span>}
                  </div>
                  {t.reason && <p className="mt-1 whitespace-pre-line text-slate-700">{t.reason}</p>}
                  {t.products.length > 0 && (
                    <p className="mt-1 text-xs text-slate-500">
                      예: {shown.join(', ')}
                      {rest > 0 && (
                        <button type="button" className="ml-1 text-emerald-700 hover:underline" onClick={() => setOpen({ ...open, [key]: true })}>외 {rest}개 더 보기</button>
                      )}
                    </p>
                  )}
                </li>
              )
            })}
          </ul>
          {data.truncated && <p className="mt-2 text-xs text-slate-400">건수가 많아 일부만 보여 줍니다 (전체 {data.total_rows}건).</p>}
        </>
      )}
      <p className="mt-2 text-xs text-slate-400">출처: {data?.source ?? '식약처 DUR 병용금기'}</p>
    </section>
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
          {[item.etc_otc, item.company_name, item.efficacy_group, kind === 'animal' ? null : `품목기준코드 ${item.item_code}`].filter(Boolean).join(' · ')}
          {item.ingredients.length > 0 && ` · 성분 ${item.ingredients.join(', ')}`}
        </p>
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
