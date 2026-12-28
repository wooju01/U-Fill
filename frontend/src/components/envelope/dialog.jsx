import { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useDraggable } from '../../hooks/useDraggable.js'

// 화면 가운데에 뜨는 창 (브라우저 기본 알림·확인 대신, 사용자 요청). 바깥 누르기·Esc는 닫기(취소)
// 버튼: { label, tone: 'plain'|'primary'|'danger' }. 처음엔 첫 버튼에 커서 (지우기 확인은 '취소'가 먼저 — Enter로 바로 지워지지 않게)
const TONES = {
  plain: 'border border-slate-300 text-slate-600 hover:bg-slate-50',
  primary: 'bg-emerald-600 text-white hover:bg-emerald-700',
  danger: 'bg-red-600 text-white hover:bg-red-700',
}

function Dialog({ message, actions, onClose }) {
  const first = useRef(null)
  // 제목 줄이 없는 작은 창이라 창 어디든(버튼 빼고) 끌어 옮김 (사용자 요청)
  const { boxProps, handleProps, backdropProps } = useDraggable()
  useEffect(() => {
    first.current?.focus()
    const onKey = (e) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])
  return createPortal(
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/30" {...backdropProps(onClose)}>
      <div
        role="alertdialog"
        aria-modal="true"
        className="w-80 rounded-lg bg-white p-5 text-center shadow-xl"
        {...boxProps}
        {...handleProps}
        style={{ ...boxProps.style, ...handleProps.style }}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="text-sm text-slate-800">{message}</div>
        <div className="mt-4 flex flex-wrap justify-center gap-2">
          {actions.map((a, i) => (
            <button
              key={a.label}
              ref={i === 0 ? first : undefined}
              type="button"
              onClick={a.onClick}
              className={`rounded px-3 py-1.5 text-sm ${TONES[a.tone ?? 'plain']}`}
            >
              {a.label}
            </button>
          ))}
        </div>
      </div>
    </div>,
    document.body,
  )
}

// 가운데 창을 열고 누른 버튼의 value를 돌려준다 (바깥 누르기·Esc는 null). [ask, 화면에 넣을 창]
export function useDialog() {
  const [dialog, setDialog] = useState(null)
  const ask = useCallback(
    (message, actions) =>
      new Promise((resolve) => {
        const done = (value) => {
          setDialog(null)
          resolve(value)
        }
        setDialog({ message, actions: actions.map((a) => ({ ...a, onClick: () => done(a.value ?? null) })), onClose: () => done(null) })
      }),
    [],
  )
  return [ask, dialog && <Dialog {...dialog} />]
}

export const OK = [{ label: '확인', tone: 'primary', value: true }]
