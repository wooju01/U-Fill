import { useState } from 'react'
import { getComboTaboos } from '../../api'
import { useApi } from '../../hooks/useApi.js'
import WarningBadge from '../common/WarningBadge.jsx'
import { ErrorMessage } from '../common/Status.jsx'

// 이 성분이 든 제품은 처음 몇 개만 보여 주고 나머지는 '외 N개'
const PRODUCT_PREVIEW = 3

// 병용금기: 이 약과 함께 먹으면 안 되는 성분 (사람 약만, 식약처 DUR 실시간 조회)
export default function ComboTaboos({ id }) {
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
