import { Link } from 'react-router-dom'
import { ROUTES } from '../../constants/routes.js'

// 답변 근거. 출처 종류마다 색을 달리한다: 식약처(공식) / 우리 약 정보 / 백과사전(확인 필요)
function SourceCard({ tone, badge, title, sub, quotes = [], href, to }) {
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
        {/* 답의 근거가 된 설명서 원문 문장 (증상으로 약 찾기) */}
        {quotes.map((q, i) => (
          <span key={i} className="mt-0.5 block line-clamp-3 opacity-90">
            {q.section}: “{q.text}”
          </span>
        ))}
      </span>
    </>
  )
  const cls = `flex items-start gap-2 rounded-lg border px-2.5 py-1.5 text-xs hover:brightness-95 ${tones[tone]}`
  if (to) return <Link to={to} className={cls}>{body}</Link>
  return <a href={href} target="_blank" rel="noopener noreferrer" className={cls}>{body}</a>
}

// 같은 자료는 카드 하나로 묶는다 (같은 약의 여러 항목, 같은 항목·원문이 두 번 와도 한 번만).
// 화면에서 묶으므로 예전에 저장된 대화의 근거도 같이 묶인다
function group(items, keyOf) {
  const groups = new Map()
  for (const s of items) {
    const key = keyOf(s)
    const g = groups.get(key) ?? { ...s, key, sections: [], quotes: [] }
    if (s.section_type && !g.sections.includes(s.section_type)) g.sections.push(s.section_type)
    if (s.quote && !g.quotes.some((q) => q.section === s.section_type && q.text === s.quote)) {
      g.quotes.push({ section: s.section_type, text: s.quote })
    }
    groups.set(key, g)
  }
  return [...groups.values()]
}

// 식약처: 같은 설명서 주소면 한 장 (주소가 없으면 제품명·출처로)
const groupLabels = (list) => group(list, (s) => s.url || `${s.product_name}|${s.source}`)
// 우리 약: 같은 약 번호면 한 장 (효능·부작용·주의사항 → '효능·부작용·주의사항')
const groupOurs = (list) => group(list, (s) => `${s.kind}:${s.drug_id}`)
// 백과사전: 같은 글 주소면 한 장
const groupWeb = (list) => group(list, (w) => w.url || w.title)

export default function SourceList({ sources = [], labelSources = [], webSources = [] }) {
  if (!sources.length && !labelSources.length && !webSources.length) return null
  return (
    <div className="mt-3 space-y-1.5 border-t border-slate-100 pt-3">
      <p className="text-[11px] font-medium text-slate-400">근거 자료</p>
      <div className="grid gap-1.5 sm:grid-cols-2">
        {groupLabels(labelSources).map((s) => (
          <SourceCard key={s.key} tone="official" badge="식약처" title={s.product_name} sub={`${s.sections.join('·')} · ${s.source}`} quotes={s.quotes} href={s.url} />
        ))}
        {groupOurs(sources).map((s) => (
          <SourceCard key={s.key} tone="ours" badge="우리 약" title={s.product_name} sub={`${s.sections.join('·')} · ${s.source}`} to={ROUTES.drugDetail(s.kind, s.drug_id)} />
        ))}
        {groupWeb(webSources).map((w) => (
          <SourceCard key={w.key} tone="web" badge="확인 필요" title={w.title} href={w.url} />
        ))}
      </div>
      {webSources.length > 0 && (
        <p className="text-[11px] text-amber-700">백과사전 내용은 복약 기준으로 확인된 정보가 아니에요. 링크에서 직접 확인하세요.</p>
      )}
    </div>
  )
}
