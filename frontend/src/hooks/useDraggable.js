import { useCallback, useRef, useState } from 'react'

// 가운데 뜨는 창을 마우스로 끌어 옮긴다 (사용자 요청: 모든 창).
// handleProps를 붙인 곳(보통 제목 줄)을 끌면 boxProps를 붙인 창이 따라 움직이고, 두 번 누르면 가운데로 돌아간다.
// 버튼·입력 칸·링크·목록을 누를 때는 옮기지 않고, 창이 화면 밖으로 다 나가지 않게 막는다.
// backdropProps(onClose)는 바깥 배경에 붙인다: 창을 끌다가 바깥에서 손을 떼도 닫히지 않고, 바깥에서 눌렀다 뗐을 때만 닫힌다
const SKIP = 'button, input, textarea, select, a, label, ul, [data-no-drag]'
const KEEP_X = 80 // 화면 안에 남길 창 너비(px)
const KEEP_Y = 48 // 화면 아래에 남길 높이(px)

export function useDraggable() {
  const [offset, setOffset] = useState({ x: 0, y: 0 })
  const move = useRef(null)
  const downOnBackdrop = useRef(false)

  const reset = useCallback(() => setOffset({ x: 0, y: 0 }), [])

  const handleProps = {
    onPointerDown: (e) => {
      if (e.button !== 0 || e.target.closest(SKIP)) return
      const win = e.currentTarget.closest('[data-drag-box]') ?? e.currentTarget
      move.current = { x: e.clientX, y: e.clientY, ox: offset.x, oy: offset.y, rect: win.getBoundingClientRect() }
      e.currentTarget.setPointerCapture(e.pointerId)
      e.preventDefault()
    },
    onPointerMove: (e) => {
      const m = move.current
      if (!m) return
      const dx = Math.min(window.innerWidth - KEEP_X - m.rect.left, Math.max(KEEP_X - m.rect.right, e.clientX - m.x))
      const dy = Math.min(window.innerHeight - KEEP_Y - m.rect.top, Math.max(-m.rect.top, e.clientY - m.y))
      setOffset({ x: m.ox + dx, y: m.oy + dy })
    },
    onPointerUp: () => {
      move.current = null
    },
    onPointerCancel: () => {
      move.current = null
    },
    onDoubleClick: (e) => {
      if (!e.target.closest(SKIP)) reset()
    },
    style: { cursor: 'move', touchAction: 'none', userSelect: 'none' },
    title: '끌어서 창을 옮길 수 있어요 (두 번 누르면 가운데로)',
  }

  const boxProps = {
    'data-drag-box': '',
    style: { transform: `translate(${offset.x}px, ${offset.y}px)` },
  }

  const backdropProps = (onClose) => ({
    onPointerDown: (e) => {
      downOnBackdrop.current = e.target === e.currentTarget
    },
    onClick: (e) => {
      if (onClose && downOnBackdrop.current && e.target === e.currentTarget) onClose()
    },
  })

  return { boxProps, handleProps, backdropProps, reset }
}
