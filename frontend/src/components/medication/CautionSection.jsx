import { useEffect, useRef, useState } from 'react'
import { getMedicationCautionCombinations, getMedicationCautions } from '../../api'

// 종류별 색. 병용금기·하루 용량은 빨강, 나머지는 노랑, 마약류 안내는 보라
const TONE = {
  taboo: 'border-red-200 bg-red-50 text-red-700',
  over_dose: 'border-red-200 bg-red-50 text-red-700',
  narcotic: 'border-violet-200 bg-violet-50 text-violet-700',
}
const DEFAULT_TONE = 'border-amber-200 bg-amber-50 text-amber-800'
// 급한 것부터
const ORDER = ['taboo', 'over_dose', 'long_use', 'same_ingredient', 'same_efficacy', 'narcotic']

const shortDate = (iso) => {
  const [, m, d] = iso.split('-')
  return `${+m}/${+d}`
}

function period(c) {
  if (!c.first_date || !c.last_date) return ''
  return c.first_date === c.last_date ? shortDate(c.first_date) : `${shortDate(c.first_date)}~${shortDate(c.last_date)}`
}

function CautionItem({ c }) {
  return (
    <li className={`rounded-2xl border p-2.5 text-xs ${TONE[c.type] ?? DEFAULT_TONE}`}>
      <p className="break-keep text-sm font-bold">{c.title}</p>
      {c.cases.map((x, i) => (
        <p key={i} className="mt-1 break-words font-semibold text-slate-800">
          {period(x) && <span className="mr-1 font-normal text-slate-500">{period(x)}</span>}
          {x.drugs.join(', ')}
        </p>
      ))}
      {c.basis && <p className="mt-1 font-semibold">{c.basis}</p>}
      <p className="mt-1 break-keep text-slate-600">{c.message}</p>
      <p className="mt-1 text-[11px] text-slate-500">{c.source}</p>
    </li>
  )
}

// 접어 둔 목록 (확인하지 못한 약·기준이 없는 약)
function MoreList({ title, children }) {
  return (
    <details className="mt-2 text-xs text-slate-600">
      <summary className="cursor-pointer font-semibold text-slate-500 hover:text-slate-700">{title}</summary>
      <div className="mt-1 space-y-1">{children}</div>
    </details>
  )
}

const EMPTY = { data: null, error: null, loading: true }

// 설정 카드 안의 '복용 주의' 칸: 최근 한 달 동안 먹은 약에서 확인할 점. 처음엔 접혀 있고,
// 펼쳤을 때만 조회한다 (식약처 조회가 느림). 하루 용량·기간·마약류를 먼저 보여 주고 조합은 이어서 붙인다.
// 같은 약 목록(meds)으로 이미 조회했으면 접었다 펴도 다시 부르지 않고, 목록이 바뀌었으면 펼쳐 있을 때 다시 조회한다
export default function CautionSection({ meds }) {
  const [open, setOpen] = useState(false)
  const [basic, setBasic] = useState(EMPTY)
  const [combo, setCombo] = useState(EMPTY)
  const [tries, setTries] = useState(0)
  const asked = useRef(null) // 마지막으로 조회한 것 {meds, tries}

  useEffect(() => {
    if (!open || !meds) return
    if (asked.current?.meds === meds && asked.current.tries === tries) return
    const mine = { meds, tries }
    asked.current = mine
    const live = () => asked.current === mine // 그사이 새로 조회했으면 늦게 온 결과는 버린다
    setBasic(EMPTY)
    setCombo(EMPTY)
    const load = (fn, set) =>
      fn()
        .then((data) => live() && set({ data, error: null, loading: false }))
        .catch((error) => live() && set({ data: null, error, loading: false }))
    // 약 정보 조회를 두 번 하지 않게 차례로 (첫 조회 결과를 서버가 기억한다)
    load(getMedicationCautions, setBasic).then(() => live() && load(getMedicationCautionCombinations, setCombo))
  }, [open, meds, tries])

  const results = [basic.data, combo.data].filter(Boolean)
  const cautions = results.flatMap((r) => r.cautions).sort((a, b) => ORDER.indexOf(a.type) - ORDER.indexOf(b.type))
  // 같은 약이 두 결과에 모두 있으면 이유를 합친다
  const unchecked = new Map()
  for (const u of results.flatMap((r) => r.unchecked)) {
    unchecked.set(u.name, new Set([...(unchecked.get(u.name) ?? []), u.reason]))
  }
  const noLimit = basic.data?.no_limit ?? []
  const loading = basic.loading || combo.loading
  const failed = basic.error || combo.error
  const medCount = results[0]?.med_count

  return (
    <>
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        aria-label={open ? '복용 주의 접기' : '복용 주의 펴기'}
        className="mt-2 flex w-full items-center gap-1 border-t border-slate-100 pt-2 text-amber-600 hover:text-amber-800"
      >
        <span className="flex-1 text-left text-sm font-bold">
          복용 주의{cautions.length > 0 && <span className="ml-1 text-red-600">{cautions.length}</span>}
        </span>
        <svg viewBox="0 0 12 12" aria-hidden
          className={`h-3 w-3 shrink-0 origin-center transition-transform duration-300 ${open ? '' : 'rotate-180'}`}>
          <path d="M2 7.5 6 3.5 10 7.5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </button>
      {open && (
        <div className="mt-1 xl:max-h-[calc(100vh-20rem)] xl:overflow-y-auto">
          <p className="text-xs text-slate-500">
            최근 한 달 동안 먹은 약{medCount != null && ` ${medCount}개`}을 식약처 자료와 견줬어요.
          </p>
          {cautions.length > 0 && (
            <ul className="mt-2 space-y-2">
              {cautions.map((c, i) => <CautionItem key={`${c.type}${i}`} c={c} />)}
            </ul>
          )}
          {loading && (
            <p className="mt-2 text-xs font-semibold text-slate-400" role="status">
              {basic.loading ? '하루 용량·복용 기간을 확인하는 중…' : '함께 먹은 약의 조합을 확인하는 중…'} 처음에는 2분쯤 걸릴 수 있어요.
            </p>
          )}
          {!loading && !failed && medCount === 0 && (
            <p className="mt-2 text-xs font-semibold text-slate-500">최근 한 달 동안 먹은 약 기록이 없어요.</p>
          )}
          {!loading && !failed && medCount > 0 && cautions.length === 0 && (
            <p className="mt-2 text-xs font-semibold text-slate-600">
              확인된 주의 사항이 없어요. 안전하다는 뜻은 아니니 궁금한 점은 약사에게 물어보세요.
            </p>
          )}
          {!loading && failed && (
            <div className="mt-2 text-xs text-slate-600">
              <p>{basic.error ? failed.message : '함께 먹은 약의 조합은 확인하지 못했어요.'}</p>
              <button type="button" onClick={() => setTries((n) => n + 1)} className="mt-1 font-bold text-emerald-700 hover:underline">
                다시 확인하기
              </button>
            </div>
          )}
          {unchecked.size > 0 && (
            <MoreList title={`확인하지 못한 약 ${unchecked.size}개`}>
              {[...unchecked].map(([name, reasons]) => (
                <p key={name} className="break-words"><b>{name}</b> {[...reasons].join(' ')}</p>
              ))}
            </MoreList>
          )}
          {noLimit.length > 0 && (
            <MoreList title={`용량·기간 기준이 없는 약 ${noLimit.length}개`}>
              <p className="break-keep">식약처 DUR에 기준 정보가 없어요. 많이 먹어도 된다는 뜻은 아니에요.</p>
              <p className="break-words font-semibold">{noLimit.join(', ')}</p>
            </MoreList>
          )}
          <p className="mt-2 border-t border-slate-100 pt-2 text-[11px] text-slate-400">
            의학적 조언이 아닌 정보 제공이에요. 약을 스스로 끊거나 바꾸지 마세요.
          </p>
        </div>
      )}
    </>
  )
}
