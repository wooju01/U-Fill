import { useEffect, useRef, useState } from 'react'

// 입력창. Enter로 보내고 Shift+Enter로 줄을 바꾼다. 글이 길어지면 높이가 늘어난다.
// 📎로 약 봉투·처방전·약 상자 사진을 붙일 수 있다 (사진만 보내도 된다).
// 📎를 누르면 사진 종류를 고른다: 약 봉투·처방전(지금 되는 것) / 알약(준비 중 — 알약 사진 찾기가 끝나면 연결, 사용자 결정)
// 휴대폰(sm 미만)인지. 긴 안내 문구가 좁은 입력칸에서 4줄로 접혀 입력칸이 커지므로 짧은 문구를 쓴다
function useNarrow() {
  const query = '(max-width: 639px)'
  const [narrow, setNarrow] = useState(() => typeof window !== 'undefined' && window.matchMedia(query).matches)
  useEffect(() => {
    const mq = window.matchMedia(query)
    const onChange = () => setNarrow(mq.matches)
    mq.addEventListener('change', onChange)
    return () => mq.removeEventListener('change', onChange)
  }, [])
  return narrow
}

export default function ChatComposer({ value, onChange, onSend, disabled, image, onImage }) {
  const narrow = useNarrow()
  const ref = useRef(null)
  const fileRef = useRef(null)
  const menuRef = useRef(null)
  const [menu, setMenu] = useState(false)

  // 메뉴 밖을 누르거나 Esc를 누르면 닫는다
  useEffect(() => {
    if (!menu) return
    const close = (e) => {
      if (e.type === 'keydown' ? e.key === 'Escape' : !menuRef.current?.contains(e.target)) setMenu(false)
    }
    document.addEventListener('mousedown', close)
    document.addEventListener('keydown', close)
    return () => {
      document.removeEventListener('mousedown', close)
      document.removeEventListener('keydown', close)
    }
  }, [menu])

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

  function onPick(e) {
    const file = e.target.files?.[0]
    e.target.value = '' // 같은 사진을 다시 고를 수 있게
    if (file) onImage(file)
  }

  return (
    <form onSubmit={(e) => { e.preventDefault(); onSend() }} className="rounded-2xl border border-slate-200 bg-white p-2 shadow-sm focus-within:border-emerald-400 focus-within:ring-2 focus-within:ring-emerald-100">
      {image && (
        <div className="mb-2 flex items-center gap-2 rounded-xl bg-slate-50 p-1.5">
          <img src={image.preview} alt="첨부한 사진" className="h-12 w-12 rounded-lg object-cover" />
          <p className="min-w-0 flex-1 text-xs text-slate-500">
            사진에서 약 이름을 찾아요. 찾은 이름을 확인한 뒤 질문해요.
            <span className="block text-slate-400">사진은 저장하지 않아요.</span>
          </p>
          <button type="button" onClick={() => onImage(null)} aria-label="사진 빼기" className="h-7 w-7 shrink-0 rounded-full text-slate-400 hover:bg-slate-200 hover:text-slate-600">✕</button>
        </div>
      )}
      <div className="flex items-end gap-1 min-[400px]:gap-2">
        <input ref={fileRef} type="file" accept="image/*" onChange={onPick} className="hidden" />
        <div ref={menuRef} className="relative shrink-0">
          {menu && (
            <div className="absolute bottom-11 left-0 z-20 w-56 rounded-xl border border-slate-200 bg-white p-1 text-left text-sm shadow-lg">
              <p className="px-3 pb-1 pt-1.5 text-xs text-slate-400">어떤 사진인가요?</p>
              <button
                type="button"
                onClick={() => {
                  setMenu(false)
                  fileRef.current?.click()
                }}
                className="flex w-full items-start gap-2 rounded-lg px-3 py-2 hover:bg-emerald-50"
              >
                <span>📄</span>
                <span>
                  <span className="block font-medium text-slate-700">약 봉투·처방전</span>
                  <span className="block text-xs text-slate-500">약 상자처럼 약 이름이 적힌 사진</span>
                </span>
              </button>
              <button type="button" disabled className="flex w-full cursor-not-allowed items-start gap-2 rounded-lg px-3 py-2 opacity-60">
                <span>💊</span>
                <span>
                  <span className="block font-medium text-slate-700">
                    알약 <span className="ml-1 rounded bg-slate-100 px-1.5 py-0.5 text-[10px] font-normal text-slate-500">준비 중</span>
                  </span>
                  <span className="block text-xs text-slate-500">알약 낱알 사진 (각인·모양·색으로 찾기)</span>
                </span>
              </button>
            </div>
          )}
        <button
          type="button"
          disabled={disabled}
          onClick={() => setMenu((v) => !v)}
          aria-label="사진 첨부"
          aria-expanded={menu}
          title="사진 첨부 (약 봉투·처방전·약 상자)"
          className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full text-slate-500 transition hover:bg-slate-100 hover:text-emerald-700 disabled:opacity-40"
        >
          <svg viewBox="0 0 20 20" fill="currentColor" className="h-5 w-5"><path fillRule="evenodd" d="M15.62 4.38a2.75 2.75 0 0 0-3.89 0l-6.5 6.5a1.5 1.5 0 1 0 2.12 2.12l5.97-5.97a.75.75 0 1 1 1.06 1.06l-5.97 5.97a3 3 0 1 1-4.24-4.24l6.5-6.5a4.25 4.25 0 1 1 6.01 6.01l-6.5 6.5a.75.75 0 0 1-1.06-1.06l6.5-6.5a2.75 2.75 0 0 0 0-3.89Z" clipRule="evenodd" /></svg>
        </button>
        </div>
        <textarea
          ref={ref}
          rows={1}
          value={value}
          maxLength={2000}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={onKeyDown}
          placeholder={image
            ? (narrow ? '궁금한 점 (비워도 돼요)' : '사진 속 약에 대해 궁금한 점 (비워도 돼요)')
            : (narrow ? '약에 대해 물어보세요' : '약 이름과 함께 물어보세요 (예: 타이레놀 먹고 술 마셔도 돼?)')}
          className="max-h-36 min-w-0 flex-1 resize-none bg-transparent px-1 py-1.5 min-[400px]:px-2 text-sm outline-none placeholder:text-slate-400"
        />
        <button
          disabled={disabled || (!value.trim() && !image)}
          aria-label="보내기"
          className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-emerald-600 text-white transition hover:bg-emerald-700 disabled:bg-slate-200 disabled:text-slate-400"
        >
          <svg viewBox="0 0 20 20" fill="currentColor" className="h-4 w-4"><path d="M3.1 2.3a.75.75 0 0 0-.9.97l2.1 6.23H11a.75.75 0 0 1 0 1.5H4.3l-2.1 6.23a.75.75 0 0 0 .9.97 60.4 60.4 0 0 0 14.6-7.36.75.75 0 0 0 0-1.24A60.4 60.4 0 0 0 3.1 2.3Z" /></svg>
        </button>
      </div>
    </form>
  )
}
