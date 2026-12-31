import { useEffect, useState } from 'react'

// 사진 분석 진행 상황 (약 봉투·알약이 같이 씀): 끝난 단계는 ✔(실패는 ✕), 지금 단계는 ⏳, 남은 단계는 흐리게.
// steps: [{ key, label, failed, detail, note }] — detail은 단계 옆 글(지난 초를 받는 함수도 됨), note는 지금 단계 아래 초록 글
// since: 지금 단계를 시작한 시각. 다른 화면에 갔다 와도 초를 이어서 센다
export default function StepProgress({ steps, current, since }) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    setNow(Date.now())
    const timer = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(timer)
  }, [since])
  const seconds = since ? Math.max(0, Math.floor((now - since) / 1000)) : 0
  const index = steps.findIndex((s) => s.key === current)
  return (
    <ol className="space-y-1 rounded-lg border border-slate-200 bg-white p-4 text-sm">
      {steps.map(({ key, label, failed, detail, note }, i) => {
        const done = i < index
        const active = i === index
        const text = typeof detail === 'function' ? detail(seconds) : detail
        const color = done ? (failed ? 'text-amber-700' : 'text-emerald-700') : active ? 'font-medium text-slate-800' : 'text-slate-400'
        return (
          <li key={key} className={color}>
            <span className="inline-block w-5">{done ? (failed ? '✕' : '✔') : active ? '⏳' : '·'}</span>
            {label}
            {(done || active) && text && <span className="ml-2 font-normal text-slate-500">{text}</span>}
            {active && note && (
              <p className="ml-5 break-words font-normal text-emerald-700" aria-live="polite">
                {note}
              </p>
            )}
          </li>
        )
      })}
    </ol>
  )
}
