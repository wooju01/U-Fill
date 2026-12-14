import { useState } from 'react'

// 에이전트가 단계마다 생각하고 부른 도구를 보여 준다.
// 일하는 중(live)에는 호출마다 한 행씩 + 맨 아래 지금 하는 일을 보여 주고,
// 끝나면 "N단계 · 성공 M · 결과 없음 K (· 실패 F) · 우리 약 3 · 식약처 1" (도구별 부른 횟수, 처음 부른 순서) 요약으로 접는다 (눌러서 단계별 생각을 펼칠 수 있음).
function StepIcon({ step }) {
  if (step.pending) return <span className="mt-0.5 h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-emerald-500 border-t-transparent" />
  if (step.found) return <span className="mt-0.5 flex h-3 w-3 shrink-0 items-center justify-center rounded-full bg-emerald-500 text-[8px] text-white">✓</span>
  // 호출은 됐는데 결과가 없음 — 실패(✕)와 구분해 회색 줄표
  if (!step.failed) return <span className="mt-0.5 flex h-3 w-3 shrink-0 items-center justify-center rounded-full border-2 border-slate-300 text-[8px] text-slate-400">–</span>
  return <span className="mt-0.5 flex h-3 w-3 shrink-0 items-center justify-center rounded-full border-2 border-red-300 text-[8px] text-red-400">✕</span>
}

// 도구 호출 한 건의 상태 문구 (호출 중 / 성공 / 결과 없음 / 실패)
// 결과 없음 = 호출은 됐는데 찾은 게 없음, 실패 = 오류로 호출이 끝나지 못함 (Chat.jsx failPendingSteps)
function stepStatus(step) {
  if (step.pending) return '도구 호출 중'
  if (step.found) return '호출 성공'
  return step.failed ? '호출 실패' : '결과 없음'
}
function statusColor(step) {
  if (step.pending || step.found) return 'text-emerald-600'
  return step.failed ? 'text-red-400' : 'text-slate-400'
}

function StepRow({ step }) {
  return (
    <div className="min-w-0">
      <p className={step.pending ? 'font-medium text-emerald-700' : 'text-slate-600'}>
        {step.tool}
        {step.query && <span className="font-normal text-slate-400"> · {step.query.slice(0, 20)}</span>}
        <span className={`ml-1 font-normal ${statusColor(step)}`}>{stepStatus(step)}</span>
      </p>
      {step.thought && <p className="text-slate-400">{step.thought}</p>}
    </div>
  )
}

// 일하는 중: 호출마다 한 행씩 + 맨 아래 지금 하는 일. 넘치면 말줄임
// 계획 중에는 AI가 쓰고 있는 생각(thought)을 받는 대로 커서와 함께 보여 준다
function LiveLine({ steps, status, thought, answering }) {
  const last = steps[steps.length - 1]
  const current = last?.pending ? last : null
  const planning = !current && thought
  return (
    <div className="mb-2 min-w-0 text-xs">
      {steps.length > 0 && (
        <ol className="space-y-1.5 border-l-2 border-emerald-100 pl-3">
          {steps.map((st, i) => (
            <li key={i} className="flex gap-2" title={st.thought}>
              <StepIcon step={st} />
              <StepRow step={st} />
            </li>
          ))}
        </ol>
      )}
      <div className="mt-1.5 flex min-w-0 items-center gap-2" title={current?.thought || thought}>
        <span className="h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-emerald-500 border-t-transparent" />
        {/* 도구를 쓰는 중이면 그 단계, 생각하는 중이면 다음 단계 번호, 답을 쓰는 중이면 '답변' */}
        <span className="shrink-0 rounded bg-emerald-50 px-1.5 text-[10px] font-medium text-emerald-700">
          {current ? `${steps.length}단계` : answering ? '답변' : `${steps.length + 1}단계`}
        </span>
        <span className="truncate font-medium text-emerald-700">
          {current ? `${current.tool} 도구 호출 중` : planning ? '생각하는 중' : status}
        </span>
      </div>
      {planning && (
        <p className="mt-0.5 truncate pl-5 text-slate-500">
          {thought}
          <span className="ml-0.5 inline-block h-3 w-px animate-pulse bg-slate-400 align-middle" />
        </p>
      )}
    </div>
  )
}

export default function AgentTrace({ steps, live = false, status, thought, answering = false }) {
  const [open, setOpen] = useState(false)
  if (live) return status || steps.length ? <LiveLine steps={steps} status={status} thought={thought} answering={answering} /> : null
  if (!steps.length) return null

  const ok = steps.filter((s) => !s.pending && s.found).length
  const empty = steps.filter((s) => !s.pending && !s.found && !s.failed).length
  const fail = steps.filter((s) => !s.pending && !s.found && s.failed).length
  // 같은 도구를 여러 번 부르면 이름을 되풀이하지 않고 횟수로 센다
  const counts = new Map()
  for (const s of steps) {
    const name = s.tool.replace(' 정보 검색', '').replace(' 약 설명서', '')
    counts.set(name, (counts.get(name) ?? 0) + 1)
  }
  const tools = [...counts].map(([name, n]) => `${name} ${n}`).join(' · ')
  return (
    <div className="mb-2 text-xs">
      <button type="button" onClick={() => setOpen(!open)} className="flex items-center gap-1.5 rounded-full bg-slate-100 px-2.5 py-1 text-slate-500 hover:bg-slate-200">
          <span>🔎</span>
          <span>
            {steps.length}단계 · 성공 {ok} · 결과 없음 {empty}{fail ? ` · 실패 ${fail}` : ''} · {tools}
          </span>
          <span className="text-slate-400">{open ? '▲' : '▼'}</span>
      </button>
      {open && (
        <ol className="mt-2 space-y-2 border-l-2 border-slate-100 pl-3">
          {steps.map((st, i) => (
            <li key={i} className="flex gap-2">
              <StepIcon step={st} />
              <StepRow step={st} />
            </li>
          ))}
        </ol>
      )}
    </div>
  )
}
