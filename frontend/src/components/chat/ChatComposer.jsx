import { useEffect, useRef } from 'react'

// 입력창. Enter로 보내고 Shift+Enter로 줄을 바꾼다. 글이 길어지면 높이가 늘어난다.
export default function ChatComposer({ value, onChange, onSend, disabled }) {
  const ref = useRef(null)

  useEffect(() => {
    const el = ref.current
    if (!el) return
    el.style.height = 'auto'
    el.style.height = `${Math.min(el.scrollHeight, 140)}px`
  }, [value])

  function onKeyDown(e) {
    // 한글 입력 중(조합 중) Enter는 글자 확정이므로 보내지 않는다
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault()
      onSend()
    }
  }

  return (
    <form onSubmit={(e) => { e.preventDefault(); onSend() }} className="flex items-end gap-2 rounded-2xl border border-slate-200 bg-white p-2 shadow-sm focus-within:border-emerald-400 focus-within:ring-2 focus-within:ring-emerald-100">
      <textarea
        ref={ref}
        rows={1}
        value={value}
        maxLength={2000}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={onKeyDown}
        placeholder="약 이름과 함께 물어보세요 (예: 타이레놀 먹고 술 마셔도 돼?)"
        className="max-h-36 flex-1 resize-none bg-transparent px-2 py-1.5 text-sm outline-none placeholder:text-slate-400"
      />
      <button
        disabled={disabled || !value.trim()}
        aria-label="보내기"
        className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-emerald-600 text-white transition hover:bg-emerald-700 disabled:bg-slate-200 disabled:text-slate-400"
      >
        <svg viewBox="0 0 20 20" fill="currentColor" className="h-4 w-4"><path d="M3.1 2.3a.75.75 0 0 0-.9.97l2.1 6.23H11a.75.75 0 0 1 0 1.5H4.3l-2.1 6.23a.75.75 0 0 0 .9.97 60.4 60.4 0 0 0 14.6-7.36.75.75 0 0 0 0-1.24A60.4 60.4 0 0 0 3.1 2.3Z" /></svg>
      </button>
    </form>
  )
}
