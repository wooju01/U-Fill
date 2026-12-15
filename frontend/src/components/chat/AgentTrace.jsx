import { useState } from 'react'

// 에이전트가 단계마다 부른 도구를 답 흐름 그 자리에 묶어 보여 준다.
// 말풍선은 하나 — 도구 묶음과 답 토막이 위에서 아래로 번갈아 나온다.
// rounds: 답이 오기 전에 부른 묶음(at=0)이 위에, 답 중간에 다시 부른 묶음이 그 자리에.
// 기록으로 다시 연 답(서버 extra.steps)에는 위치 기록(at)이 없어 전부 위에 한 묶음으로 나온다.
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
    </div>
  )
}

// 답이 얼마나 와 있을 때 도구를 부르기 시작했는지(at) 기준으로 묶는다.
// at이 같은 연속 호출 = 한 묶음 (기록으로 연 답은 at이 없어 전부 0 → 위에 한 묶음)
export function groupSteps(steps) {
  const groups = []
  for (const step of steps) {
    const at = step.at ?? 0
    const last = groups[groups.length - 1]
    if (last && last.at === at) last.steps.push(step)
    else groups.push({ at, steps: [step] })
  }
  return groups
}

// 도구 한 묶음. 기본은 접어 두고 눌러서 펼친다 (일하는 중에도)
export function ToolGroup({ group, live }) {
  const { steps } = group
  const [open, setOpen] = useState(false)
  const pending = steps.filter((s) => s.pending).length
  const current = [...steps].reverse().find((s) => s.pending)
  const ok = steps.filter((s) => !s.pending && s.found).length
  const empty = steps.filter((s) => !s.pending && !s.found && !s.failed).length
  const fail = steps.filter((s) => !s.pending && !s.found && s.failed).length
  // 같은 도구를 여러 번 부르면 이름을 되풀이하지 않고 도구별 횟수로 센다
  const counts = new Map()
  for (const s of steps) {
    const name = s.tool.replace(' 정보 검색', '').replace(' 약 설명서', '')
    counts.set(name, (counts.get(name) ?? 0) + 1)
  }
  const tools = [...counts].map(([name, n]) => `${name} ${n}`).join(' · ')
  return (
    <div className="mb-2 text-xs">
      <button type="button" onClick={() => setOpen(!open)} className="flex items-center gap-1.5 rounded-full bg-slate-100 px-2.5 py-1 text-slate-500 hover:bg-slate-200">
        {current ? (
          <span className="h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-emerald-500 border-t-transparent" />
        ) : (
          <span>🔎</span>
        )}
        <span>
          {steps.length}단계{pending ? ` · 진행 중 ${pending}` : ''} · 성공 {ok} · 결과 없음 {empty}{fail ? ` · 실패 ${fail}` : ''} · {tools}
        </span>
        {current && <span className="font-medium text-emerald-700">{current.tool} 호출 중</span>}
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

// 일하는 중 맨 아래 한 줄: 지금 하는 일 (도구 묶음 사이 답 토막 뒤에 붙는다)
// 계획을 세우는 중에는 AI가 쓰고 있는 생각(thought)을 받는 대로 커서와 함께 보여 준다
export function TraceFooter({ steps, status, thought, answering }) {
  const last = steps[steps.length - 1]
  const current = last?.pending ? last : null
  const planning = !current && thought
  return (
    <div className="mb-2 flex min-w-0 items-center gap-2 text-xs" title={current?.thought || thought}>
      <span className="h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-emerald-500 border-t-transparent" />
      {/* 도구를 쓰는 중이면 그 단계, 답을 쓰는 중이면 '답변', 생각하는 중이면 다음 단계 번호 */}
      <span className="shrink-0 rounded bg-emerald-50 px-1.5 text-[10px] font-medium text-emerald-700">
        {current ? `${steps.length}단계` : answering ? '답변' : `${steps.length + 1}단계`}
      </span>
      <span className="truncate font-medium text-emerald-700">
        {current ? `${current.tool} 도구 호출 중` : planning ? '생각하는 중' : status}
      </span>
      {planning && (
        <span className="truncate text-slate-500">
          {thought}
          <span className="ml-0.5 inline-block h-3 w-px animate-pulse bg-slate-400 align-middle" />
        </span>
      )}
    </div>
  )
}
