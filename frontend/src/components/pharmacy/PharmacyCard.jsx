import { useEffect, useRef } from 'react'
import { PlaceActions, PlaceDetail } from './PlaceInfo.jsx'
import { KINDS, STATUS, distanceText, hoursText, statusText } from './pharmacyFormat.js'

// 약국·병원 한 줄. 누르면 지도에서 고르고 자세한 정보를 펼친다
export default function PharmacyCard({ item, selected, isSample, onSelect }) {
  const ref = useRef(null)
  const kind = KINDS[item.kind]
  const today = hoursText(item.open_time, item.close_time)

  // 지도에서 고르면 목록에서도 보이게 (목록 안에서만 스크롤)
  useEffect(() => {
    const list = ref.current?.parentElement
    if (!selected || !list) return
    const card = ref.current.getBoundingClientRect()
    const box = list.getBoundingClientRect()
    if (card.top < box.top || card.bottom > box.bottom) list.scrollTop += card.top - box.top
  }, [selected])

  return (
    <li ref={ref} className={`rounded-lg border bg-white ${selected ? 'border-emerald-500' : 'border-slate-200'}`}>
      <button
        type="button"
        aria-expanded={selected}
        onClick={() => onSelect(selected ? null : item.id)}
        className="w-full rounded-lg p-3 text-left hover:bg-slate-50"
      >
        <span className="flex items-start gap-2">
          <span className={`shrink-0 rounded px-1.5 py-0.5 text-xs font-medium ${kind.badge}`}>{item.kind_name || kind.label}</span>
          <span className="min-w-0 flex-1 font-semibold">{item.name}</span>
          <span className={`shrink-0 rounded px-2 py-0.5 text-xs font-medium ${STATUS[item.status].badge}`}>{statusText(item)}</span>
        </span>
        <span className="mt-1 block text-sm text-slate-600">
          <b className="font-semibold text-slate-800">{distanceText(item.distance_m)}</b> · {today ? `오늘 ${today}` : `오늘 ${kind.hours} 정보 없음`}
        </span>
        <span className="mt-0.5 block text-sm text-slate-500">{item.address}</span>
      </button>
      {selected && (
        <div className="border-t border-slate-100 p-3">
          <PlaceDetail kind={item.kind} id={item.id} />
          {!isSample && <PlaceActions item={item} />}
        </div>
      )}
    </li>
  )
}
