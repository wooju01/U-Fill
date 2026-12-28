import { Link } from 'react-router-dom'
import { ROUTES } from '../../constants/routes.js'

// 답변 근거. 출처 종류마다 색을 달리한다: 식약처(공식) / 우리 약 정보 / 백과사전(확인 필요) / 내 정보 기록
function SourceCard({ tone, badge, title, sub, quotes = [], href, to }) {
  const tones = {
    official: 'border-emerald-200 bg-emerald-50 text-emerald-900',
    ours: 'border-sky-200 bg-sky-50 text-sky-900',
    web: 'border-amber-200 bg-amber-50 text-amber-900',
    record: 'border-violet-200 bg-violet-50 text-violet-900',
  }
  const badges = { official: 'bg-emerald-600', ours: 'bg-sky-600', web: 'bg-amber-500', record: 'bg-violet-600' }
  const body = (
    <>
      <span className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold text-white ${badges[tone]}`}>{badge}</span>
      <span className="min-w-0">
        {/* 휴대폰은 약 이름만(줄바꿈 허용), 항목·출처 설명과 원문 문장은 넓은 화면에서만 */}
        <span className="block break-all font-medium sm:truncate">{title}</span>
        {sub && <span className="hidden truncate opacity-70 sm:block">{sub}</span>}
        {/* 답의 근거가 된 설명서 원문 문장 (증상으로 약 찾기) */}
        {quotes.length > 0 && (
          <span className="hidden sm:block">
            {quotes.map((q, i) => (
              <span key={i} className="mt-0.5 block line-clamp-3 opacity-90">
                {q.section}: “{q.text}”
              </span>
            ))}
          </span>
        )}
      </span>
    </>
  )
  const cls = `flex min-w-0 items-start gap-2 rounded-lg border px-2.5 py-1.5 text-xs hover:brightness-95 ${tones[tone]}`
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
// 백과사전: 같은 제목이면 한 장. 네이버 지식백과는 같은 제목 글이 여러 사전에 있어 주소가 달라서
// (실측: '두통 - 네이버 지식백과' 두 장이 서로 다른 글) 주소는 모아 두고 카드 안에 '글 1 · 글 2'로 단다
function groupWeb(list) {
  const groups = new Map()
  for (const w of list) {
    const key = (w.title || w.url).replace(/\s+/g, ' ').trim()
    const g = groups.get(key) ?? { key, title: w.title, urls: [] }
    if (w.url && !g.urls.includes(w.url)) g.urls.push(w.url)
    groups.set(key, g)
  }
  return [...groups.values()]
}

// 백과사전 카드: 제목은 첫 글로, 같은 제목 글이 더 있으면 아래에 '글 1 · 글 2 …' 링크
function WebCard({ title, urls }) {
  const cls = 'flex min-w-0 items-start gap-2 rounded-lg border border-amber-200 bg-amber-50 px-2.5 py-1.5 text-xs text-amber-900'
  return (
    <div className={cls}>
      <span className="shrink-0 rounded bg-amber-500 px-1.5 py-0.5 text-[10px] font-semibold text-white">확인 필요</span>
      <span className="min-w-0">
        <a href={urls[0]} target="_blank" rel="noopener noreferrer" className="block break-all font-medium hover:underline sm:truncate">
          {title}
        </a>
        {urls.length > 1 && (
          <span className="mt-0.5 flex flex-wrap gap-x-2 opacity-80">
            {urls.map((u, i) => (
              <a key={u} href={u} target="_blank" rel="noopener noreferrer" className="underline hover:opacity-100">
                글 {i + 1}
              </a>
            ))}
          </span>
        )}
      </span>
    </div>
  )
}

export default function SourceList({ sources = [], labelSources = [], webSources = [], recordSources = [] }) {
  if (!sources.length && !labelSources.length && !webSources.length && !recordSources.length) return null
  return (
    <div className="mt-3 space-y-1.5 border-t border-slate-100 pt-3">
      <p className="text-[11px] font-medium text-slate-400">근거 자료</p>
      <div className="grid gap-1.5 sm:grid-cols-2">
        {/* 내 약·내 기록 도구: 목록이 내 정보 기록에서 왔다는 카드, 누르면 내 정보 화면 */}
        {(recordSources ?? []).map((r, i) => (
          <SourceCard key={`record-${i}`} tone="record" badge="내 정보" title={r.title} sub={r.detail} to={ROUTES.medications} />
        ))}
        {groupLabels(labelSources).map((s) => (
          <SourceCard key={s.key} tone="official" badge="식약처" title={s.product_name} sub={`${s.sections.join('·')} · ${s.source}`} quotes={s.quotes} href={s.url} />
        ))}
        {groupOurs(sources).map((s) => (
          <SourceCard key={s.key} tone="ours" badge="우리 약" title={s.product_name} sub={`${s.sections.join('·')} · ${s.source}`} to={ROUTES.drugDetail(s.kind, s.drug_id)} />
        ))}
        {groupWeb(webSources).map((w) => (
          <WebCard key={w.key} title={w.title} urls={w.urls} />
        ))}
      </div>
      {webSources.length > 0 && (
        <p className="text-[11px] text-amber-700">백과사전 내용은 복약 기준으로 확인된 정보가 아니에요. 링크에서 직접 확인하세요.</p>
      )}
    </div>
  )
}
