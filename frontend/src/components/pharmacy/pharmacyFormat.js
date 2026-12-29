// 약국/병원 찾기 화면에서 같이 쓰는 글자 모양

// 종류: mark는 핀 글자, openPin은 열려 있을 때 핀 색, word는 상태 이름에 쓰는 말
export const KINDS = {
  pharmacy: { label: '약국', mark: '약', openPin: '#059669', badge: 'bg-emerald-50 text-emerald-700', word: '영업', hours: '운영 시간' },
  hospital: { label: '병원', mark: '병', openPin: '#2563eb', badge: 'bg-blue-50 text-blue-700', word: '진료', hours: '진료 시간' },
}

// 고를 수 있는 거리 범위 (m)
export const RADIUS_OPTIONS = [500, 1000, 2000, 5000]

export const STATUS = {
  open: { label: '중', badge: 'bg-emerald-100 text-emerald-800' },
  before: { label: '전', badge: 'bg-amber-100 text-amber-800', pin: '#d97706' },
  closed: { label: '종료', badge: 'bg-slate-200 text-slate-600', pin: '#64748b' },
  unknown: { label: '전화 확인', badge: 'bg-slate-100 text-slate-500', pin: '#64748b' },
}

// '영업 중'·'진료 종료' 등
export const statusText = (p) => (p.status === 'unknown' ? STATUS.unknown.label : `${KINDS[p.kind].word} ${STATUS[p.status].label}`)

// 한 건물의 약국·병원은 자료에 좌표가 똑같이 적혀 있어 핀이 겹쳐 가려진다.
// 같은 자리는 종류마다 핀 하나로 묶고(places), 약국과 병원이 함께 있으면 왼쪽(-1)·오른쪽(1)으로 나란히 둔다(side)
export function groupPins(items) {
  const pins = new Map()
  const spotOf = (p) => `${p.lat.toFixed(5)},${p.lng.toFixed(5)}` // 약 1m
  for (const p of items) {
    const key = `${p.kind}:${spotOf(p)}`
    if (!pins.has(key)) pins.set(key, { key, kind: p.kind, lat: p.lat, lng: p.lng, places: [] })
    pins.get(key).places.push(p)
  }
  return [...pins.values()].map((pin) => {
    const other = pin.kind === 'pharmacy' ? 'hospital' : 'pharmacy'
    const side = pins.has(`${other}:${spotOf(pin)}`) ? (pin.kind === 'pharmacy' ? -1 : 1) : 0
    return { ...pin, side }
  })
}

// 여러 곳을 묶은 핀은 하나라도 열려 있으면 열린 색
export function pinColor({ kind, places }) {
  const shown = places.find((p) => p.status === 'open') ?? places[0]
  return STATUS[shown.status].pin ?? KINDS[kind].openPin
}

// 핀을 누르면 고를 곳: 이미 고른 핀이면 같은 자리의 다음 곳
export const nextPlace = ({ places }, selectedId) => places[(places.findIndex((p) => p.id === selectedId) + 1) % places.length].id

export const pinTitle = ({ kind, places }) =>
  places.length > 1 ? `${places[0].name} 외 ${KINDS[kind].label} ${places.length - 1}곳` : places[0].name

// 고른 곳의 이름표. 같은 자리에 여럿이면 몇 번째인지도
export function pickedText({ places }, selectedId) {
  const i = places.findIndex((p) => p.id === selectedId)
  return places.length > 1 ? `${places[i].name} (${i + 1}/${places.length})` : places[i].name
}

export const DAY_LABELS = { 1: '월', 2: '화', 3: '수', 4: '목', 5: '금', 6: '토', 7: '일', 8: '공휴일' }

export const distanceText = (m) => (m < 1000 ? `${m}m` : `${(m / 1000).toFixed(1)}km`)

// '2500'처럼 24시를 넘기거나 닫는 시각이 더 이르면 '다음 날 01:00'
export function hoursText(open, close) {
  if (!open || !close) return ''
  if (open === '0000' && close === '2400') return '24시간'
  const clock = (t) => `${t.slice(0, 2)}:${t.slice(2)}`
  const hour = Number(close.slice(0, 2))
  if (hour > 24 || (hour === 24 && close !== '2400')) {
    return `${clock(open)} ~ 다음 날 ${String(hour - 24).padStart(2, '0')}:${close.slice(2)}`
  }
  return `${clock(open)} ~ ${close < open ? '다음 날 ' : ''}${clock(close)}`
}
