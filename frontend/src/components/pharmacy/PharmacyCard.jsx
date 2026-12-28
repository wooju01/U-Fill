import { useEffect, useRef } from 'react'
import { getPlaceDetail } from '../../api'
import { useApi } from '../../hooks/useApi.js'
import { ErrorMessage, Loading } from '../common/Status.jsx'
import { DAY_LABELS, KINDS, STATUS, distanceText, hoursText, statusText } from './pharmacyFormat.js'

// 요일별 운영 시간, 병원은 진료과목도 (카드를 펼칠 때 불러온다)
function PlaceDetail({ kind, id }) {
  const { data, error, loading } = useApi(() => getPlaceDetail(kind, id), [kind, id])
  if (loading) return <Loading />
  if (error) return <ErrorMessage error={error} />
  return (
    <>
      {data.departments.length > 0 && (
        <p className="mb-2 text-sm">
          <span className="text-slate-500">진료과목</span> {data.departments.join(', ')}
        </p>
      )}
      {data.hours.length === 0 && <p className="text-sm text-slate-500">등록된 {KINDS[kind].hours}이 없어요.</p>}
      <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-sm">
        {data.hours.map((h) => (
          <div key={h.day} className="contents">
            <dt className="text-slate-500">{DAY_LABELS[h.day]}</dt>
            <dd>{hoursText(h.open_time, h.close_time)}</dd>
          </div>
        ))}
      </dl>
      {data.hours.length > 0 && <p className="mt-2 text-xs text-slate-400">표시되지 않은 요일은 쉬거나 등록된 시간이 없는 날이에요.</p>}
    </>
  )
}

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
          {!isSample && (
            <div className="mt-3 flex flex-wrap gap-2 text-sm">
              {item.tel && (
                <a href={`tel:${item.tel.replace(/[^\d+]/g, '')}`} className="rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-50">
                  전화 {item.tel}
                </a>
              )}
              <a
                href={`https://map.kakao.com/link/to/${encodeURIComponent(item.name.replaceAll(',', ' '))},${item.lat},${item.lng}`}
                target="_blank"
                rel="noreferrer"
                className="rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-50"
              >
                카카오맵 길찾기
              </a>
            </div>
          )}
        </div>
      )}
    </li>
  )
}
