import { useEffect, useRef, useState } from 'react'
import { useApi } from '../hooks/useApi.js'
import { ErrorMessage, Loading } from '../components/common/Status.jsx'
import TodayTimeline, { parseDay, todayMidnight } from '../components/drug/TodayTimeline.jsx'
import { addMedication, listMedications } from '../api'
import { TIME_SLOTS } from '../constants/drugs.js'
import { buttonClass, inputClass } from '../styles/classes.js'

export default function Medications() {
  const meds = useApi(listMedications)
  // 처방일자는 기본 오늘, 복용일수는 기본 30일 (빈값도 허용이라 타임라인 강제 없음)
  const todayStr = () => {
    const t = new Date()
    const p = (n) => String(n).padStart(2, '0')
    return `${t.getFullYear()}-${p(t.getMonth() + 1)}-${p(t.getDate())}`
  }
  const [form, setForm] = useState({ direct_name: '', time_slots: ['아침'], memo: '', dispense_date: todayStr(), days_total: '30' })
  const [error, setError] = useState(null)
  const [addOpen, setAddOpen] = useState(false)
  // 목록에서 약을 누르면 타임라인 블록으로 점프한다
  const [jump, setJump] = useState(null)
  const jumpTo = (t) => setJump({ t, n: Date.now() })
  // 행 높이를 화면 남은 만큼으로 고정한다 (양쪽 카드 아래가 맞아떨어지고 페이지 스크롤이 안 생기게)
  const rowRef = useRef(null)
  const [rowH, setRowH] = useState(null)
  useEffect(() => {
    const mq = window.matchMedia('(min-width: 1024px)')
    const measure = () => {
      const el = rowRef.current
      if (!el || !mq.matches) { setRowH(null); return }
      setRowH(Math.max(320, Math.round(window.innerHeight - el.getBoundingClientRect().top - 24)))
    }
    measure()
    window.addEventListener('resize', measure)
    mq.addEventListener('change', measure)
    return () => {
      window.removeEventListener('resize', measure)
      mq.removeEventListener('change', measure)
    }
  }, [])

  function toggleSlot(slot) {
    setForm((f) => ({
      ...f,
      time_slots: f.time_slots.includes(slot) ? f.time_slots.filter((s) => s !== slot) : [...f.time_slots, slot],
    }))
  }

  async function submit(e) {
    e.preventDefault()
    setError(null)
    // 체크박스를 다 풀면 서버가 422를 뱉으니 먼저 막는다
    if (!form.time_slots.length) {
      setError(new Error('복용 시간대를 하나 이상 고르세요.'))
      return
    }
    const direct = (form.direct_name || '').trim()
    if (!direct) {
      setError(new Error('약 이름을 입력하세요.'))
      return
    }
    try {
      await addMedication({
        drug_id: null,
        product_name: direct,
        time_slots: form.time_slots,
        memo: form.memo || null,
        dispense_date: (form.dispense_date || '').replaceAll('-', ''),
        days_total: (form.days_total || '').trim(),
      })
      meds.reload()
      // 들어가면 폼을 닫고 이름·메모를 비운다 (날짜·일수·시간대는 유지)
      setForm((f) => ({ ...f, direct_name: '', memo: '' }))
      setAddOpen(false)
    } catch (err) {
      setError(err)
    }
  }

  return (
    <div className="space-y-6">
      {meds.loading && <Loading />}
      {/* 사용자 화면 가득 쓴다 (폭 제한 없음) */}
      <div className="relative left-1/2 w-screen max-w-none -translate-x-1/2">
      <div className="w-full px-4">
      <div ref={rowRef} className="lg:flex lg:items-stretch lg:gap-4" style={rowH != null ? { height: `${rowH}px` } : undefined}>
        <div className="min-w-0 flex-1 lg:flex lg:min-h-0 lg:flex-col">
          <div className="lg:min-h-0 lg:flex-1">
            {meds.data && <TodayTimeline items={meds.data.items} jump={jump} />}
          </div>
          <ErrorMessage error={meds.error} />
        </div>
        {/* 처방 목록 + 약 추가: 타임라인 안쪽 오른쪽에 상시 고정. 행 높이에 맞춰 늘어나고 안에서는 따로 돈다 */}
        <aside className="mt-6 w-full shrink-0 lg:mt-0 lg:w-[280px] lg:overflow-y-auto">
          <div>
            {/* 폼은 버튼 바로 밑에서 목록 위로 덧씌우며 펼친다 (밑에 있으면 가려져서) */}
            <div className="relative">
              <div className="mb-2 flex items-center justify-between">
                <h2 className="text-sm font-semibold text-slate-600">처방 목록</h2>
                <button type="button" onClick={() => setAddOpen((o) => !o)}
                  aria-expanded={addOpen} aria-label={addOpen ? '약 추가 닫기' : '약 추가 열기'}
                  className="flex h-6 w-6 items-center justify-center rounded-full border border-slate-300 bg-white text-slate-600 hover:bg-slate-100">
                  <span className="relative block h-4 w-4 text-base leading-none">
                    <span className={`absolute inset-0 flex items-center justify-center transition-all duration-300 ${addOpen ? 'scale-50 opacity-0' : 'scale-100 opacity-100'}`}>+</span>
                    <span className={`absolute inset-0 flex items-center justify-center transition-all duration-300 ${addOpen ? 'scale-100 opacity-100' : 'scale-50 opacity-0'}`}>−</span>
                  </span>
                </button>
              </div>
              {/* +/− 버튼으로 부드럽게 펼쳤다 접는다 (grid-rows 트릭) */}
              <div className={`absolute left-0 right-0 top-full z-10 grid transition-[grid-template-rows] duration-300 ease-out ${addOpen ? 'grid-rows-[1fr]' : 'grid-rows-[0fr]'}`}>
              <div className="overflow-hidden">
              <form onSubmit={submit} className="space-y-2 rounded-lg border border-slate-200 bg-white p-3 shadow-lg">
              <h2 className="text-sm font-semibold">약 추가</h2>
              <input className={`${inputClass} w-full`} placeholder="약 이름 입력" value={form.direct_name}
                onChange={(e) => setForm({ ...form, direct_name: e.target.value })} />
              <div className="flex flex-wrap gap-2 text-xs">
                {TIME_SLOTS.map((slot) => (
                  <label key={slot} className="flex items-center gap-1">
                    <input type="checkbox" checked={form.time_slots.includes(slot)} onChange={() => toggleSlot(slot)} />
                    {slot}
                  </label>
                ))}
              </div>
              <div className="flex gap-2">
                <label className="flex-1 text-xs text-slate-500">처방일자
                  <input type="date" className={`${inputClass} mt-0.5 w-full`} value={form.dispense_date}
                    onChange={(e) => setForm({ ...form, dispense_date: e.target.value })} />
                </label>
                <label className="w-20 text-xs text-slate-500">복용일수
                  <input type="number" min="1" max="3650" className={`${inputClass} mt-0.5 w-full`} value={form.days_total}
                    onChange={(e) => setForm({ ...form, days_total: e.target.value })} />
                </label>
              </div>
              <input className={`${inputClass} w-full`} placeholder="메모 (선택)" value={form.memo}
                onChange={(e) => setForm({ ...form, memo: e.target.value })} />
              <ErrorMessage error={error} />
              <button className={buttonClass}>추가</button>
            </form>
              </div>
              </div>
            </div>
            <MedGroups
              items={meds.data?.items ?? []}
              onJump={jumpTo}
            />
          </div>
        </aside>
      </div>
      </div>
      </div>
    </div>
  )
}

// 조제일자별 칸 목록 (서랍 사이드바 안, 세로 쌓기).
// 최신 조제일이 먼저 나오고, 조제일자 없는 직접 등록분은 맨 앞에 둔다.
function MedGroups({ items, onJump }) {
  // 키는 YYYYMMDD로 통일한다 (대시·점 섞인 값도 같은 칸에 모인다)
  const pad2 = (n) => String(n).padStart(2, '0')
  const byDate = new Map()
  const undated = []
  items.forEach((m) => {
    const d = parseDay(m.dispense_date)
    if (!d) { undated.push(m); return }
    const key = `${d.getFullYear()}${pad2(d.getMonth() + 1)}${pad2(d.getDate())}`
    if (!byDate.has(key)) byDate.set(key, [])
    byDate.get(key).push(m)
  })
  // YYYYMMDD 문자열이라 사전식 정렬이 날짜 순서와 같다
  const dates = [...byDate.keys()].sort((a, b) => (a < b ? 1 : -1))
  // 여러 해가 섞이면 연도까지 적는다 (같은 월일이 똑같이 보이지 않게)
  const multiYear = new Set(dates.map((d) => d.slice(0, 4))).size > 1
  const dateLabel = (d) => multiYear
    ? `${+d.slice(2, 4)}/${+d.slice(4, 6)}/${+d.slice(6, 8)} 조제`
    : `${+d.slice(4, 6)}/${+d.slice(6, 8)} 조제`
  const groups = [
    ...(undated.length ? [{ key: 'direct', label: '직접 등록', meds: undated }] : []),
    ...dates.map((d) => ({
      key: d,
      label: dateLabel(d),
      meds: byDate.get(d),
    })),
  ]
  if (!groups.length) return null
  return (
    <div className="flex flex-col gap-2">
      {groups.map((g) => (
        <section key={g.key} className="w-full rounded-lg border border-slate-200 bg-white">
          <h3 className="border-b border-slate-100 px-2 py-1.5 text-center text-xs font-semibold text-slate-600">
            {g.label} · {g.meds.length}건
          </h3>
          <ul className="space-y-1 p-1.5">
            {g.meds.map((m) => {
              const name = m.product_name || m.drug_name
              const start = parseDay(m.dispense_date)
              const sub = (m.time_slots || []).join(' · ')
              return (
                <li key={m.id}>
                  <button
                    onClick={() => onJump(start ? start.getTime() : todayMidnight().getTime())}
                    title={name}
                    className="flex w-full flex-col items-center justify-center rounded-md border border-slate-300 bg-slate-100 px-2 py-1.5 hover:bg-slate-200"
                  >
                    <span className="block w-max max-w-[220px] truncate px-1 text-xs font-semibold text-slate-700">{name}</span>
                    {(sub || m.memo) && (
                      <span className="block max-w-full truncate text-[10px] text-slate-500">{sub}{m.memo && ` · ${m.memo}`}</span>
                    )}
                  </button>
                </li>
              )
            })}
          </ul>
        </section>
      ))}
    </div>
  )
}
