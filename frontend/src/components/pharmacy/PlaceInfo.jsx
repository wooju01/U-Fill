import { getPlaceDetail } from '../../api'
import { useApi } from '../../hooks/useApi.js'
import { ErrorMessage, Loading } from '../common/Status.jsx'
import { DAY_LABELS, KINDS, hoursText } from './pharmacyFormat.js'

// 약국·병원 한 곳의 자세한 정보 (목록 카드와 작은 정보창이 같이 씀)

// 요일별 운영 시간, 병원은 진료과목도 (카드를 펼치거나 정보창을 열 때 불러온다)
export function PlaceDetail({ kind, id }) {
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

// 전화·길찾기 버튼 (예시 데이터에는 붙이지 않는다)
export function PlaceActions({ item }) {
  return (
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
  )
}
