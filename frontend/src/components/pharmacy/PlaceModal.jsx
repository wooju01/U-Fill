import { useEffect, useState } from 'react'
import { createPortal } from 'react-dom'
import { useDraggable } from '../../hooks/useDraggable.js'
import { PlaceActions, PlaceDetail } from './PlaceInfo.jsx'
import { KINDS, STATUS, distanceText, hoursText, statusText } from './pharmacyFormat.js'

const GAP = 24 // 화면 왼쪽 끝(대화 목록 옆)과 창 사이 (px)

// 넓은 화면에서 창을 둘 왼쪽 자리: 지도 카드가 들어 있는 스크롤 영역(채팅의 대화 칸)의 왼쪽 끝.
// 지도를 덜 가리게 하려는 것 (사용자 결정). 좁은 화면은 옆자리가 없어 가운데에 둔다 (null)
function leftSpot(card) {
  if (!card || !window.matchMedia('(min-width: 1024px)').matches) return null
  let box = card.parentElement
  while (box && !/auto|scroll/.test(getComputedStyle(box).overflowY)) box = box.parentElement
  return (box?.getBoundingClientRect().left ?? 0) + GAP
}

// 지도 핀을 누르면 뜨는 작은 정보창: 영업 상태·거리·주소·요일별 시간(병원은 진료과목)·전화·길찾기.
// places는 같은 자리(핀 하나)에 있는 곳들. 창이 핀을 가려 다시 누르기 어려우므로 창 안에서 넘겨 본다.
// cardRef: 지도 카드 (창을 처음 띄울 자리를 정하는 데 씀)
// 닫기: ✕·Esc·창 바깥 누르기, 제목 줄을 끌어 옮긴다 (다른 창과 같은 방식)
export default function PlaceModal({ item, places, isSample, cardRef, onSelect, onClose }) {
  const { boxProps, handleProps, backdropProps } = useDraggable()
  const [left] = useState(() => leftSpot(cardRef?.current))
  const kind = KINDS[item.kind]
  const today = hoursText(item.open_time, item.close_time)
  const at = places.findIndex((p) => p.id === item.id)
  const move = (step) => onSelect(places[(at + step + places.length) % places.length].id)

  useEffect(() => {
    const onKey = (e) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  const stepClass = 'rounded border border-slate-300 px-2 py-0.5 text-slate-600 hover:bg-slate-50'
  return createPortal(
    <div className={`fixed inset-0 z-50 flex items-center bg-black/30 p-4 ${left === null ? 'justify-center' : ''}`} {...backdropProps(onClose)}>
      <div
        role="dialog"
        aria-modal="true"
        aria-label={item.name}
        className="flex max-h-[75vh] w-full max-w-sm flex-col rounded-lg bg-white shadow-xl"
        {...boxProps}
        // 배경 여백(p-4) 16px을 빼고, 창이 오른쪽 밖으로 나가지 않게 막는다 (창 너비 24rem + 양쪽 여백 2rem)
        style={{ ...boxProps.style, marginLeft: left === null ? undefined : `max(0px, min(${left - 16}px, calc(100vw - 26rem)))` }}
      >
        <div className="flex items-start justify-between gap-2 border-b border-slate-200 px-4 py-3" {...handleProps} title="끌어서 창을 옮길 수 있어요 (두 번 누르면 처음 자리로)">
          <div className="min-w-0">
            <span className="flex flex-wrap items-center gap-1.5 text-xs font-medium">
              <span className={`rounded px-1.5 py-0.5 ${kind.badge}`}>{item.kind_name || kind.label}</span>
              <span className={`rounded px-1.5 py-0.5 ${STATUS[item.status].badge}`}>{statusText(item)}</span>
              {isSample && <span className="rounded bg-amber-100 px-1.5 py-0.5 text-amber-900">예시 데이터</span>}
            </span>
            <p className="mt-1 font-bold text-slate-900">{item.name}</p>
          </div>
          <button type="button" onClick={onClose} aria-label="닫기" className="rounded px-2 py-1 text-slate-500 hover:bg-slate-100">
            ✕
          </button>
        </div>
        {places.length > 1 && (
          <div className="flex items-center justify-between gap-2 border-b border-slate-100 bg-slate-50 px-4 py-1.5 text-xs text-slate-600">
            <button type="button" onClick={() => move(-1)} className={stepClass}>
              ‹ 이전
            </button>
            같은 자리의 {kind.label} {at + 1}/{places.length}
            <button type="button" onClick={() => move(1)} className={stepClass}>
              다음 ›
            </button>
          </div>
        )}
        <div className="overflow-y-auto px-4 py-3">
          <p className="text-sm text-slate-600">
            <b className="font-semibold text-slate-800">{distanceText(item.distance_m)}</b> · {today ? `오늘 ${today}` : `오늘 ${kind.hours} 정보 없음`}
          </p>
          <p className="mb-3 mt-0.5 text-sm text-slate-500">{item.address}</p>
          <PlaceDetail kind={item.kind} id={item.id} />
          {!isSample && <PlaceActions item={item} />}
          <p className="mt-3 text-xs text-slate-400">시간은 실제와 다를 수 있으니 전화로 확인하고 가세요.</p>
        </div>
      </div>
    </div>,
    document.body,
  )
}
