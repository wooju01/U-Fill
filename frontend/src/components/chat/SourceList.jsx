import { Link } from 'react-router-dom'
import { ROUTES } from '../../constants/routes.js'

// 답변 근거. 출처 종류마다 색을 달리한다: 식약처(공식) / 우리 약 정보 / 백과사전(확인 필요)
function SourceCard({ tone, badge, title, sub, href, to }) {
  const tones = {
    official: 'border-emerald-200 bg-emerald-50 text-emerald-900',
    ours: 'border-sky-200 bg-sky-50 text-sky-900',
    web: 'border-amber-200 bg-amber-50 text-amber-900',
  }
  const badges = { official: 'bg-emerald-600', ours: 'bg-sky-600', web: 'bg-amber-500' }
  const body = (
    <>
      <span className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold text-white ${badges[tone]}`}>{badge}</span>
      <span className="min-w-0">
        <span className="block truncate font-medium">{title}</span>
        {sub && <span className="block truncate opacity-70">{sub}</span>}
      </span>
    </>
  )
  const cls = `flex items-start gap-2 rounded-lg border px-2.5 py-1.5 text-xs hover:brightness-95 ${tones[tone]}`
  if (to) return <Link to={to} className={cls}>{body}</Link>
  return <a href={href} target="_blank" rel="noopener noreferrer" className={cls}>{body}</a>
}

// 같은 제품의 여러 항목(부작용·주의사항)은 카드 하나로 묶는다
function groupLabels(labelSources) {
  const groups = new Map()
  for (const s of labelSources) {
    const g = groups.get(s.url) ?? { ...s, sections: [] }
    g.sections.push(s.section_type)
    groups.set(s.url, g)
  }
  return [...groups.values()]
}

export default function SourceList({ sources = [], labelSources = [], webSources = [] }) {
  if (!sources.length && !labelSources.length && !webSources.length) return null
  return (
    <div className="mt-3 space-y-1.5 border-t border-slate-100 pt-3">
      <p className="text-[11px] font-medium text-slate-400">근거 자료</p>
      <div className="grid gap-1.5 sm:grid-cols-2">
        {groupLabels(labelSources).map((s) => (
          <SourceCard key={s.url} tone="official" badge="식약처" title={s.product_name} sub={`${s.sections.join('·')} · ${s.source}`} href={s.url} />
        ))}
        {sources.map((s, i) => (
          <SourceCard key={i} tone="ours" badge="우리 약" title={s.product_name} sub={s.section_type} to={ROUTES.drugDetail(s.kind, s.drug_id)} />
        ))}
        {webSources.map((w, i) => (
          <SourceCard key={i} tone="web" badge="확인 필요" title={w.title} href={w.url} />
        ))}
      </div>
      {webSources.length > 0 && (
        <p className="text-[11px] text-amber-700">백과사전 내용은 복약 기준으로 확인된 정보가 아니에요. 링크에서 직접 확인하세요.</p>
      )}
    </div>
  )
}
