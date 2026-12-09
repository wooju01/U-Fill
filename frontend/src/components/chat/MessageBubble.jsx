import { useTypewriter } from '../../hooks/useTypewriter.js'
import AgentTrace from './AgentTrace.jsx'
import SourceList from './SourceList.jsx'

function Avatar() {
  return <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-emerald-100 text-base">💊</div>
}

// 말풍선 하나. 도우미 답변은 생각 과정 → 답변(타자 효과) → 근거 순서로 보여 준다.
// 약 이름 제안 ("혹시 이 약인가요?"). 누르면 그 이름으로 다시 묻는다
function Suggestions({ items, onPick }) {
  return (
    <div className="mt-3 flex flex-wrap gap-1.5">
      {items.map((s) => (
        <button
          key={s.name}
          type="button"
          onClick={() => onPick(s)}
          className="rounded-full border border-emerald-300 bg-emerald-50 px-3 py-1 text-xs font-medium text-emerald-800 hover:bg-emerald-100"
        >
          💊 {s.name}
        </button>
      ))}
    </div>
  )
}

export default function MessageBubble({ message, onSuggest }) {
  const { shown, typing } = useTypewriter(message.content ?? '', message.animate)

  if (message.role === 'user') {
    return (
      <div className="flex justify-end">
        <div className="max-w-[80%] whitespace-pre-wrap rounded-2xl rounded-br-md bg-emerald-600 px-4 py-2.5 text-sm leading-6 text-white shadow-sm">
          {message.content}
        </div>
      </div>
    )
  }

  const working = message.pending && !message.content
  const finished = !message.pending && !typing
  return (
    <div className="flex items-start gap-2">
      <Avatar />
      <div
        className={`max-w-[85%] rounded-2xl rounded-tl-md px-4 py-3 text-sm leading-6 shadow-sm ${
          message.emergency ? 'border border-red-300 bg-red-50 text-red-900' : 'border border-slate-100 bg-white text-slate-800'
        }`}
      >
        {message.emergency && <p className="mb-1 text-xs font-semibold text-red-700">🚨 응급 안내</p>}
        <AgentTrace steps={message.steps ?? []} live={message.pending} status={working ? message.status : '답변 쓰는 중'} />
        {shown && (
          <p className="whitespace-pre-wrap">
            {shown}
            {(typing || message.pending) && <span className="ml-0.5 inline-block h-4 w-0.5 translate-y-0.5 animate-pulse bg-emerald-500" />}
          </p>
        )}
        {finished && message.suggestions?.length > 0 && onSuggest && <Suggestions items={message.suggestions} onPick={onSuggest} />}
        {finished && <SourceList sources={message.sources} labelSources={message.labelSources} webSources={message.webSources} />}
      </div>
    </div>
  )
}
