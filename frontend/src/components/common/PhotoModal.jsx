import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useDraggable } from '../../hooks/useDraggable.js'

// 약 봉투 화면과 AI 채팅이 같이 쓰는 사진 크게 보기 창 (처음엔 pages/EnvelopeUpload.jsx 안에 있었음)
// 사진 크게 보기 창: 줄이지 않은 원본 파일을 처음엔 창 크기에 맞춰 보여 준다. ✕·Esc·바깥 누르기로 닫힘 (DrugDetailModal과 같은 방식).
// 확대·축소: ＋/－ 버튼, 마우스 휠, '창에 맞추기'·'원본 크기'. 확대하면 끌어서 옮긴다 (사용자 요청)
// 창 자체는 머리줄을 끌어 옮기고, 머리줄을 두 번 누르면 가운데로 돌아간다 (사용자 요청)
const ZOOM_MIN = 0.1 // 원본 대비 배율
const ZOOM_MAX = 4

// 배율 칸: 누르면 정해 둔 배율 목록이 나오고, 숫자를 직접 쳐서 Enter를 눌러도 바뀐다 (사용자 결정).
// 범위(10~400%) 밖의 숫자는 가장 가까운 끝값으로, 숫자가 아니면 원래 배율로 되돌린다
const ZOOM_PRESETS = [25, 50, 100, 150, 200, 300]

function ZoomInput({ percent, onChange }) {
  const [text, setText] = useState(null) // 고치는 중인 글자 (null이면 지금 배율을 보여 줌)
  const [open, setOpen] = useState(false)

  function apply(value) {
    const n = parseFloat(String(value).replace('%', ''))
    if (Number.isFinite(n) && n > 0) onChange(Math.min(ZOOM_MAX * 100, Math.max(ZOOM_MIN * 100, n)))
    setText(null)
    setOpen(false)
  }

  return (
    <div className="relative">
      <input
        type="text"
        inputMode="decimal"
        aria-label="배율"
        value={text ?? `${percent}%`}
        onFocus={(e) => {
          setText(String(percent))
          setOpen(true)
          requestAnimationFrame(() => e.target.select())
        }}
        onChange={(e) => setText(e.target.value)}
        onBlur={() => {
          setText(null)
          setOpen(false)
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            apply(text)
            e.currentTarget.blur()
          } else if (e.key === 'Escape') {
            // 창은 닫지 않고 배율 칸만 그만 고친다
            e.stopPropagation()
            e.currentTarget.blur()
          }
        }}
        className="w-16 rounded border border-slate-300 bg-white px-1 py-1 text-center text-sm tabular-nums text-slate-700 hover:bg-slate-50 focus:border-emerald-500 focus:outline-none"
      />
      {open && (
        <ul className="absolute left-1/2 top-full z-10 mt-1 w-20 -translate-x-1/2 overflow-hidden rounded border border-slate-200 bg-white py-1 text-sm shadow-lg">
          {ZOOM_PRESETS.map((p) => (
            <li key={p}>
              <button
                type="button"
                // 누르는 순간 칸에서 포커스가 빠져 목록이 닫히지 않게
                onMouseDown={(e) => e.preventDefault()}
                onClick={(e) => {
                  apply(p)
                  e.currentTarget.closest('div')?.querySelector('input')?.blur()
                }}
                className={`w-full px-2 py-1 text-center tabular-nums hover:bg-emerald-50 ${p === percent ? 'font-semibold text-emerald-700' : 'text-slate-700'}`}
              >
                {p}%
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

export default function PhotoModal({ url, onClose, title = '분석한 사진', alt = '분석한 약 봉투 사진 원본' }) {
  const box = useRef(null)
  const [natural, setNatural] = useState(null) // 원본 크기 {w, h}
  const [scale, setScale] = useState(null) // 원본 대비 배율 (null이면 창에 맞춤)
  const drag = useRef(null)
  const { boxProps, handleProps, backdropProps } = useDraggable() // 제목 줄을 끌어 창을 옮김 (사용자 요청)

  useEffect(() => {
    const onKey = (e) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', onKey)
    // 창이 열린 동안 뒤 화면은 스크롤되지 않게
    const overflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    return () => {
      window.removeEventListener('keydown', onKey)
      document.body.style.overflow = overflow
    }
  }, [onClose])

  // 창에 다 들어오는 배율 (작은 사진은 키우지 않음)
  const fitScale = () => {
    const el = box.current
    if (!el || !natural) return 1
    return Math.min(1, (el.clientWidth - 24) / natural.w, (el.clientHeight - 24) / natural.h)
  }
  const current = scale ?? fitScale()
  const clamp = (v) => Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, v))

  // 배율을 바꾸면서 (cx, cy) 지점(상자 기준, 없으면 가운데)에 있던 사진 부분이 그 자리에 남게 한다.
  // 사진이 상자보다 작으면 가운데 놓여 여백이 생기므로, 사진 위 위치(원본 픽셀)로 바꿔 기억했다가 새 크기로 그린 뒤 스크롤을 맞춘다
  const img = useRef(null)
  const anchor = useRef(null)
  function zoomTo(next, cx, cy) {
    const el = box.current
    next = clamp(next)
    if (el && img.current && natural) {
      const x = cx ?? el.clientWidth / 2
      const y = cy ?? el.clientHeight / 2
      const r = img.current.getBoundingClientRect()
      const b = el.getBoundingClientRect()
      const px = Math.min(natural.w, Math.max(0, (b.left + x - r.left) / current))
      const py = Math.min(natural.h, Math.max(0, (b.top + y - r.top) / current))
      anchor.current = { x, y, px, py, scale: next }
    }
    setScale(next)
  }

  useLayoutEffect(() => {
    const a = anchor.current
    const el = box.current
    if (!a || !el || !img.current) return
    anchor.current = null
    const r = img.current.getBoundingClientRect()
    const b = el.getBoundingClientRect()
    // 사진 왼쪽 위가 스크롤 내용 안에서 놓인 자리
    const left = r.left - b.left + el.scrollLeft
    const top = r.top - b.top + el.scrollTop
    el.scrollLeft = left + a.px * a.scale - a.x
    el.scrollTop = top + a.py * a.scale - a.y
  }, [scale])

  // 휠로 확대·축소 (뒤 화면이 스크롤되지 않게 passive가 아닌 이벤트로 받음)
  useEffect(() => {
    const el = box.current
    if (!el) return
    const onWheel = (e) => {
      e.preventDefault()
      const r = el.getBoundingClientRect()
      zoomTo(current * (e.deltaY < 0 ? 1.15 : 1 / 1.15), e.clientX - r.left, e.clientY - r.top)
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  })

  // 확대한 사진은 끌어서 옮긴다
  const onPointerDown = (e) => {
    const el = box.current
    drag.current = { x: e.clientX, y: e.clientY, left: el.scrollLeft, top: el.scrollTop }
    el.setPointerCapture(e.pointerId)
  }
  const onPointerMove = (e) => {
    const d = drag.current
    if (!d) return
    box.current.scrollLeft = d.left - (e.clientX - d.x)
    box.current.scrollTop = d.top - (e.clientY - d.y)
  }
  const endDrag = () => {
    drag.current = null
  }

  const tool = 'rounded border border-slate-300 bg-white px-2.5 py-1 text-sm text-slate-700 hover:bg-slate-100 disabled:opacity-40'

  return createPortal(
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4" {...backdropProps(onClose)}>
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="flex h-[90vh] w-full max-w-5xl flex-col rounded-lg bg-slate-50 shadow-xl"
        {...boxProps}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          className="flex flex-wrap items-center justify-between gap-3 rounded-t-lg border-b border-slate-200 bg-white px-5 py-3"
          {...handleProps}
        >
          <p className="text-lg font-bold text-slate-900">{title}</p>
          <div className="flex flex-wrap items-center gap-1.5">
            <button type="button" className={tool} onClick={() => zoomTo(current / 1.25)} disabled={current <= ZOOM_MIN} aria-label="축소">－</button>
            <ZoomInput percent={Math.round(current * 100)} onChange={(p) => zoomTo(p / 100)} />
            <button type="button" className={tool} onClick={() => zoomTo(current * 1.25)} disabled={current >= ZOOM_MAX} aria-label="확대">＋</button>
            <button type="button" className={tool} onClick={() => setScale(null)}>창에 맞추기</button>
            <button type="button" className={tool} onClick={() => zoomTo(1)}>원본 크기</button>
            <button type="button" onClick={onClose} aria-label="닫기" className="ml-2 rounded px-2 py-1 text-slate-500 hover:bg-slate-100">
              ✕
            </button>
          </div>
        </div>
        <div
          ref={box}
          className="flex min-h-0 flex-1 cursor-grab overflow-auto p-3 active:cursor-grabbing"
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={endDrag}
          onPointerCancel={endDrag}
        >
          <img
            ref={img}
            src={url}
            alt={alt}
            draggable={false}
            onLoad={(e) => setNatural({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
            style={natural ? { width: natural.w * current, height: natural.h * current, maxWidth: 'none' } : { visibility: 'hidden' }}
            className="m-auto shrink-0 select-none"
          />
        </div>
        <p className="border-t border-slate-200 px-5 py-2 text-xs text-slate-500">마우스 휠로 확대·축소하고, 사진을 끌어서 옮길 수 있어요. 창은 위 제목 줄을 끌어서 옮겨요.</p>
      </div>
    </div>,
    document.body,
  )
}
