import { useRef, useState } from 'react'
import Icon from '../common/Icon.jsx'

// 내 대화 목록 (왼쪽). 대화는 내 계정에 저장돼 다른 기기에서 로그인해도 보인다.
// 제목은 처음에 첫 질문으로 지어지고, 연필 버튼으로 직접 바꿀 수 있다 (서버 제한과 같은 100자)
const TITLE_MAX = 100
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
// 휴대폰(sm 미만): 평소엔 숨기고 open이면 왼쪽에서 서랍처럼 나온다 (onClose로 닫음). 넓은 화면은 늘 왼쪽에 보인다
export default function ConversationList({ items, currentId, busyId, onSelect, onNew, onDelete, onRename, open = false, onClose = () => {} }) {
  const [editingId, setEditingId] = useState(null)
  // (어두운 화면) 위 검색 칸 — 제목에 그 글자가 든 대화만 (화면에서만 거름)
  const [query, setQuery] = useState('')
  const q = query.trim().toLowerCase()
  const shown = q ? items.filter((c) => (c.title || '').toLowerCase().includes(q)) : items
  const [draft, setDraft] = useState('')
  // Enter로 저장하면 입력칸이 사라지며 blur도 일어난다 — 두 번 저장하지 않게
  const doneRef = useRef(false)

  function startEdit(c) {
    doneRef.current = false
    setEditingId(c.id)
    setDraft(c.title)
  }

  function finishEdit(c, save) {
    if (doneRef.current) return
    doneRef.current = true
    setEditingId(null)
    const title = draft.split(/\s+/).join(' ').trim()
    if (save && title && title !== c.title) onRename(c.id, title)
  }

  return (
    <>
    {open && <div className="fixed inset-0 z-40 bg-slate-900/40 sm:hidden" onClick={onClose} aria-hidden="true" />}
    <aside
      className={`${open ? 'fixed inset-y-0 left-0 z-50 flex w-72 max-w-[85vw] shadow-xl' : 'hidden'} shrink-0 flex-col border-r border-slate-200 bg-panel sm:static sm:z-auto sm:flex sm:w-64 sm:max-w-none sm:shadow-none lg:w-72`}
    >
      <div className="flex items-center gap-2 px-3 pt-4 pb-2">
        <label className="flex min-w-0 flex-1 items-center gap-2 rounded-full bg-bubble px-4 py-2.5 text-slate-500 ring-1 ring-slate-200 focus-within:ring-slate-300">
          <Icon name="search" className="h-5 w-5 shrink-0" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="검색"
            aria-label="대화 검색"
            className="min-w-0 flex-1 bg-transparent text-sm text-slate-900 outline-none placeholder:text-slate-500"
          />
        </label>
      </div>
      <button
        type="button"
        onClick={onNew}
        className="mx-3 mb-2 flex items-center justify-between rounded-xl px-3 py-2.5 text-sm text-slate-600 hover:bg-bubble"
      >
        새 대화
        <Icon name="plus" className="h-5 w-5" />
      </button>
      <ul className="flex-1 space-y-1 overflow-y-auto px-3 pb-3">
        {shown.length === 0 && <li className="px-3 py-3 text-xs text-slate-500">{q ? '찾는 대화가 없어요.' : '아직 대화가 없어요.'}</li>}
        {shown.map((c) => (
          <li key={c.id} className="group relative">
            {editingId === c.id ? (
              <input
                autoFocus
                value={draft}
                maxLength={TITLE_MAX}
                onChange={(e) => setDraft(e.target.value)}
                onFocus={(e) => e.target.select()}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && !e.nativeEvent.isComposing) finishEdit(c, true)
                  else if (e.key === 'Escape') finishEdit(c, false)
                }}
                onBlur={() => finishEdit(c, true)}
                aria-label="대화 제목"
                className="w-full rounded-xl bg-bubble px-3 py-2.5 text-sm text-slate-900 outline-none ring-1 ring-slate-300"
              />
            ) : (
            <>
            <button
              type="button"
              onClick={() => onSelect(c.id)}
              className={`w-full rounded-xl px-3 py-2.5 pr-14 text-left text-[15px] ${
                c.id === currentId ? 'bg-bubble text-slate-900' : 'text-slate-700 hover:bg-bubble/60'
              }`}
            >
              <span className="block truncate">{c.title}</span>
              {c.waiting ? (
                <Waiting />
              ) : c.answering || c.id === busyId ? (
                <Answering />
              ) : (
                <span className="block text-[11px] text-slate-500">{when(c.updated_at)}</span>
              )}
            </button>
            <button
              type="button"
              onClick={() => startEdit(c)}
              title="제목 바꾸기"
              aria-label="제목 바꾸기"
              className="absolute right-7 top-2 hidden rounded px-1.5 text-xs text-slate-400 hover:bg-slate-200 hover:text-slate-800 group-hover:block pointer-coarse:block"
            >
              ✎
            </button>
            <button
              type="button"
              onClick={() => onDelete(c.id)}
              title="대화 지우기"
              className="absolute right-1.5 top-2 hidden rounded px-1.5 text-xs text-slate-400 hover:bg-slate-200 hover:text-red-400 group-hover:block pointer-coarse:block"
            >
              ✕
            </button>
            </>
            )}
          </li>
        ))}
      </ul>
    </aside>
    </>
  )
}
