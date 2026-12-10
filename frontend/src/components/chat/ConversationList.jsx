// 내 대화 목록 (왼쪽). 대화는 내 계정에 저장돼 다른 기기에서 로그인해도 보인다.
function when(iso) {
  const d = new Date(iso)
  const today = new Date()
  const sameDay = d.toDateString() === today.toDateString()
  return sameDay
    ? d.toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit' })
    : d.toLocaleDateString('ko-KR', { month: 'numeric', day: 'numeric' })
}

// 답변 중 표시: 점 세 개가 차례로 깜빡인다
function Answering() {
  return (
    <span className="flex items-center gap-1 text-[11px] font-medium text-emerald-600">
      <span className="flex gap-0.5">
        {[0, 150, 300].map((d) => (
          <span key={d} className="h-1 w-1 animate-bounce rounded-full bg-emerald-500" style={{ animationDelay: `${d}ms` }} />
        ))}
      </span>
      답변 중
    </span>
  )
}

// 답변 대기 중 표시: 다른 대화의 답이 끝나면 이 대화의 답을 만든다 (서버는 답을 한 번에 하나씩 만든다)
function Waiting() {
  return (
    <span className="flex items-center gap-1 text-[11px] font-medium text-slate-400">
      <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-slate-400" />
      답변 대기 중
    </span>
  )
}

// busyId: 이 화면에서 지금 답을 받고 있는 대화방 (서버 목록의 answering보다 먼저 보인다)
// 답변 중에도 다른 대화로 옮길 수 있다 — 답은 서버에서 계속 만들어지고, 돌아오면 이어받는다
export default function ConversationList({ items, currentId, busyId, onSelect, onNew, onDelete }) {
  return (
    <aside className="hidden w-56 shrink-0 flex-col border-r border-slate-200 bg-white sm:flex">
      <div className="p-3">
        <button
          type="button"
          onClick={onNew}
          className="w-full rounded-lg border border-emerald-300 bg-emerald-50 px-3 py-2 text-sm font-medium text-emerald-800 hover:bg-emerald-100"
        >
          + 새 대화
        </button>
      </div>
      <ul className="flex-1 space-y-0.5 overflow-y-auto px-2 pb-3">
        {items.length === 0 && <li className="px-2 py-3 text-xs text-slate-400">아직 대화가 없어요.</li>}
        {items.map((c) => (
          <li key={c.id} className="group relative">
            <button
              type="button"
              onClick={() => onSelect(c.id)}
              className={`w-full rounded-lg px-3 py-2 pr-8 text-left text-sm ${
                c.id === currentId ? 'bg-emerald-100 text-emerald-900' : 'text-slate-700 hover:bg-slate-100'
              }`}
            >
              <span className="block truncate">{c.title}</span>
              {c.waiting ? (
                <Waiting />
              ) : c.answering || c.id === busyId ? (
                <Answering />
              ) : (
                <span className="block text-[11px] text-slate-400">{when(c.updated_at)}</span>
              )}
            </button>
            <button
              type="button"
              onClick={() => onDelete(c.id)}
              title="대화 지우기"
              className="absolute right-1.5 top-2 hidden rounded px-1.5 text-xs text-slate-400 hover:bg-red-50 hover:text-red-600 group-hover:block"
            >
              ✕
            </button>
          </li>
        ))}
      </ul>
    </aside>
  )
}
