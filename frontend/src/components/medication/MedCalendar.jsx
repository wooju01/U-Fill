import { useState } from 'react'
import { isHoliday } from '../../constants/holidays.js'

const WEEKDAY = ['일', '월', '화', '수', '목', '금', '토']
const pad2 = (n) => String(n).padStart(2, '0')
const keyOf = (d) => `${d.getFullYear()}${pad2(d.getMonth() + 1)}${pad2(d.getDate())}`

// 내 정보 달력. 화면 오른쪽 위에 늘 떠 있다(^로 접기).
// 약을 받은 날(조제일자)은 초록 동그라미, 복용 중인 날은 초록 밑줄, 진찰만 있는 날은 점.
// 표시된 날을 누르면 onPick(YYYYMMDD). '1년'을 누르면 12달 보기로 바뀌어 달을 고른다
// marks: { [YYYYMMDD]: { meds, visits } }, takingDays: 복용 중인 날 Set
export default function MedCalendar({ marks, takingDays, initialKey, selectedKey, onPick, defaultOpen = true }) {
  const today = new Date()
  const todayKey = keyOf(today)
  const start = initialKey && /^\d{8}$/.test(initialKey)
    ? { y: +initialKey.slice(0, 4), m: +initialKey.slice(4, 6) - 1 }
    : { y: today.getFullYear(), m: today.getMonth() }
  const [view, setView] = useState(start)
  const [yearMode, setYearMode] = useState(false)
  // 넓은 화면은 펼친 채로, 휴대폰은 맨 위에 있어 접힌 채로 시작한다(defaultOpen). 접기 버튼으로 바꿀 수 있다
  const [open, setOpen] = useState(defaultOpen)

  function move(delta) {
    setView(({ y, m }) => {
      if (yearMode) return { y: y + delta, m }
      const d = new Date(y, m + delta, 1)
      return { y: d.getFullYear(), m: d.getMonth() }
    })
  }

  // 6주(42칸) 고정: 앞뒤 달 날짜는 흐리게
  const first = new Date(view.y, view.m, 1)
  const cells = Array.from({ length: 42 }, (_, i) => new Date(view.y, view.m, 1 - first.getDay() + i))
  // 마지막 줄이 모두 다음 달이면 빼서 5주로
  const days = cells.slice(35).every((d) => d.getMonth() !== view.m) ? cells.slice(0, 35) : cells

  const arrow = 'px-1 text-xs text-slate-400 hover:text-slate-700'
  return (
    <div className="w-full rounded-3xl border border-slate-200 bg-white p-4 shadow-sm xl:w-60">
      <div className="flex items-center gap-1">
        <button type="button" onClick={() => setOpen((o) => !o)} aria-expanded={open}
          aria-label={open ? '달력 접기' : '달력 펴기'} title={open ? '접기' : '펴기'}
          className="px-1 text-slate-400 hover:text-slate-700">
          <svg viewBox="0 0 12 12" aria-hidden
            className={`h-3 w-3 shrink-0 origin-center transition-transform duration-300 ${open ? '' : 'rotate-180'}`}>
            <path d="M2 7.5 6 3.5 10 7.5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>
        <div className="flex flex-1 items-center justify-center gap-1">
          <button type="button" className={arrow} aria-label={yearMode ? '이전 해' : '이전 달'} onClick={() => move(-1)}>◀</button>
          <button type="button" onClick={() => setYearMode(false)}
            className="min-w-[5.5rem] text-center text-lg font-extrabold tracking-tight text-slate-900">
            {yearMode ? view.y : `${view.y}.${pad2(view.m + 1)}`}
          </button>
          <button type="button" className={arrow} aria-label={yearMode ? '다음 해' : '다음 달'} onClick={() => move(1)}>▶</button>
        </div>
        <button type="button" onClick={() => { setYearMode((v) => !v); setOpen(true) }}
          aria-pressed={yearMode}
          className={`px-1 text-xs ${yearMode ? 'font-bold text-emerald-600' : 'text-slate-500 hover:text-slate-800'}`}>
          {yearMode ? '1달' : '1년'}
        </button>
      </div>

      {open && !yearMode && (
        <>
          <div className="mt-1 grid grid-cols-7 text-center text-xs font-semibold text-slate-600">
            {WEEKDAY.map((w) => <span key={w} className="py-0.5">{w}</span>)}
          </div>
          <div className="grid grid-cols-7 bg-slate-100 text-center">
            {days.map((d) => {
              const key = keyOf(d)
              const inMonth = d.getMonth() === view.m
              const mark = inMonth ? marks[key] : null
              const hasMeds = mark?.meds > 0
              const hasVisits = mark?.visits > 0
              const red = d.getDay() === 0 || isHoliday(key)
              const blue = !red && d.getDay() === 6
              const color = hasMeds
                ? 'text-white'
                : !inMonth
                  ? (red ? 'text-red-300' : blue ? 'text-sky-300' : 'text-slate-300')
                  : (red ? 'text-red-500' : blue ? 'text-sky-600' : 'text-slate-600')
              const label = [
                `${d.getMonth() + 1}월 ${d.getDate()}일`,
                hasMeds && `약 ${mark.meds}개 받음`,
                hasVisits && `진찰 ${mark.visits}개`,
              ].filter(Boolean).join(', ')
              const num = (
                <span className={`relative mx-auto flex h-6 w-6 items-center justify-center text-[13px]
                  ${hasMeds ? 'rounded-full bg-emerald-500 font-bold shadow-sm' : ''} ${color}`}>
                  {d.getDate()}
                  {hasVisits && (
                    <span className={`absolute -bottom-0.5 h-1 w-1 rounded-full ${hasMeds ? 'bg-emerald-700' : 'bg-slate-500'}`} />
                  )}
                </span>
              )
              const box = `block w-full py-0.5 ${key === todayKey ? 'outline outline-1 -outline-offset-1 outline-slate-500' : ''}
                ${key === selectedKey ? 'bg-amber-100' : ''}
                ${inMonth && takingDays.has(key) ? 'shadow-[inset_0_-2px_0_0_#6ee7b7]' : ''}`
              return mark ? (
                <button key={key} type="button" onClick={() => onPick(key)} title={label}
                  aria-label={`${label} 기록으로 가기`} className={`${box} hover:bg-white`}>
                  {num}
                </button>
              ) : (
                <span key={key} title={label} className={box}>{num}</span>
              )
            })}
          </div>
          <div className="mt-1.5 flex items-center justify-center gap-2.5 text-[10px] font-semibold text-slate-500">
            <span className="flex items-center gap-1"><span className="h-2 w-2 rounded-full bg-emerald-500" />약 받은 날</span>
            <span className="flex items-center gap-1"><span className="h-0.5 w-2.5 bg-emerald-300" />복용 중</span>
            <span className="flex items-center gap-1"><span className="h-1 w-1 rounded-full bg-slate-500" />진찰</span>
          </div>
        </>
      )}

      {open && yearMode && (
        <div className="mt-1.5 grid grid-cols-3 gap-1">
          {Array.from({ length: 12 }, (_, m) => {
            const prefix = `${view.y}${pad2(m + 1)}`
            const count = Object.entries(marks).filter(([k, v]) => k.startsWith(prefix) && v.meds > 0).length
            const isNow = view.y === today.getFullYear() && m === today.getMonth()
            return (
              <button key={m} type="button" onClick={() => { setView({ y: view.y, m }); setYearMode(false) }}
                className={`rounded py-1.5 text-center text-xs ${count ? 'bg-emerald-50 font-bold text-emerald-700' : 'bg-slate-100 text-slate-500'}
                  ${isNow ? 'outline outline-1 outline-slate-500' : ''} hover:bg-white`}>
                {m + 1}월
                <span className="block text-[10px] font-semibold">{count ? `약 ${count}일` : ' '}</span>
              </button>
            )
          })}
        </div>
      )}
    </div>
  )
}
