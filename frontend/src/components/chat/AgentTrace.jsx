import { useState } from 'react'

// 에이전트가 단계마다 생각하고 부른 도구를 보여 준다.
// 일하는 중(live)에는 지금 하는 일 한 줄만 그 자리에서 바꿔 보여 주고,
// 끝나면 "N단계 · 도구 → 도구" 요약으로 접는다 (눌러서 단계별 생각을 펼칠 수 있음).
function StepIcon({ step }) {
  if (step.pending) return <span className="mt-0.5 h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-emerald-500 border-t-transparent" />
  if (step.found) return <span className="mt-0.5 flex h-3 w-3 shrink-0 items-center justify-center rounded-full bg-emerald-500 text-[8px] text-white">✓</span>
  return <span className="mt-0.5 h-3 w-3 shrink-0 rounded-full border-2 border-slate-300" />
}

// 일하는 중: 지금 하는 일 한 줄 + (있으면) AI의 생각 한 줄. 넘치면 말줄임
// 계획 중에는 AI가 쓰고 있는 생각(thought)을 받는 대로 커서와 함께 보여 준다
function LiveLine({ steps, status, thought, answering }) {
  const last = steps[steps.length - 1]
  const current = last?.pending ? last : null
  const planning = !current && thought
  return (
    <div className="mb-2 min-w-0 text-xs" title={current?.thought || thought}>
      <div className="flex min-w-0 items-center gap-2">
        <span className="h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-emerald-500 border-t-transparent" />
        {/* 도구를 쓰는 중이면 그 단계, 생각하는 중이면 다음 단계 번호, 답을 쓰는 중이면 '답변' */}
        <span className="shrink-0 rounded bg-emerald-50 px-1.5 text-[10px] font-medium text-emerald-700">
          {current ? `${steps.length}단계` : answering ? '답변' : `${steps.length + 1}단계`}
        </span>
        <span className="truncate font-medium text-emerald-700">
          {current ? `${current.tool}${current.query ? ` · ${current.query.slice(0, 20)}` : ''}` : planning ? '생각하는 중' : status}
        </span>
      </div>
      {current?.thought && <p className="mt-0.5 truncate pl-5 text-slate-400">{current.thought}</p>}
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

  return (
    <div className="mb-2 text-xs">
      <button type="button" onClick={() => setOpen(!open)} className="flex items-center gap-1.5 rounded-full bg-slate-100 px-2.5 py-1 text-slate-500 hover:bg-slate-200">
          <span>🔎</span>
          <span>
            {steps.length}단계 · {steps.map((s) => s.tool.replace(' 정보 검색', '').replace(' 약 설명서', '')).join(' → ')}
          </span>
          <span className="text-slate-400">{open ? '▲' : '▼'}</span>
      </button>
      {open && (
        <ol className="mt-2 space-y-2 border-l-2 border-slate-100 pl-3">
          {steps.map((st, i) => (
            <li key={i} className="flex gap-2">
              <StepIcon step={st} />
              <div className="min-w-0">
                <p className={st.pending ? 'font-medium text-emerald-700' : 'text-slate-600'}>
                  {st.tool}
                  {st.query && <span className="font-normal text-slate-400"> · {st.query.slice(0, 20)}</span>}
                  {!st.pending && <span className={`ml-1 font-normal ${st.found ? 'text-emerald-600' : 'text-slate-400'}`}>{st.found ? '찾음' : '결과 없음'}</span>}
                </p>
                {st.thought && <p className="text-slate-400">{st.thought}</p>}
              </div>
            </li>
          ))}
        </ol>
      )}
    </div>
  )
}
