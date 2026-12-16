import { useEffect, useRef, useState } from 'react'
import { loadKakaoMaps } from '../../utils/kakaoMap.js'
import { STATUS } from './pharmacyFormat.js'

// 약국 핀 그림 (영업 상태마다 색이 다름)
function pinImage(maps, color, selected) {
  const [w, h] = selected ? [38, 48] : [26, 33]
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 26 33"><path d="M13 32C13 32 25 20 25 12.5A12 12 0 0 0 1 12.5C1 20 13 32 13 32Z" fill="${color}" stroke="#fff" stroke-width="1.5"/><path d="M13 7v11M7.5 12.5h11" stroke="#fff" stroke-width="3"/></svg>`
  return new maps.MarkerImage(`data:image/svg+xml,${encodeURIComponent(svg)}`, new maps.Size(w, h), {
    offset: new maps.Point(w / 2, h),
  })
}

// 이름표·내 위치 점. 약국 이름은 외부 자료라 HTML이 아닌 글자(textContent)로만 넣는다
function labelNode(text, className) {
  const node = document.createElement('div')
  node.className = className
  node.textContent = text
  return node
}

// 카카오맵. 불러오지 못하면 onFail을 불러 간이 지도로 바꾸게 한다
export default function KakaoMap({ center, items, selectedId, onSelect, onFail }) {
  const boxRef = useRef(null)
  const [view, setView] = useState(null) // {maps, map}
  const handlers = useRef({})
  handlers.current = { onSelect, onFail }

  useEffect(() => {
    let alive = true
    loadKakaoMaps()
      .then((maps) => {
        if (!alive) return
        const map = new maps.Map(boxRef.current, { center: new maps.LatLng(center.lat, center.lng), level: 4 })
        map.addControl(new maps.ZoomControl(), maps.ControlPosition.RIGHT)
        setView({ maps, map })
      })
      .catch(() => alive && handlers.current.onFail())
    return () => {
      alive = false
    }
    // 지도는 한 번만 만들고, 위치가 바뀌면 아래에서 옮긴다
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // 찾는 위치
  useEffect(() => {
    if (!view) return undefined
    const position = new view.maps.LatLng(center.lat, center.lng)
    view.map.setCenter(position)
    const dot = labelNode('', 'h-4 w-4 rounded-full border-2 border-white bg-blue-600 shadow ring-4 ring-blue-500/30')
    const overlay = new view.maps.CustomOverlay({ map: view.map, position, content: dot, zIndex: 5 })
    return () => overlay.setMap(null)
  }, [view, center])

  // 약국 핀
  useEffect(() => {
    if (!view) return undefined
    const { maps, map } = view
    const drawn = items.map((p) => {
      const marker = new maps.Marker({
        map,
        position: new maps.LatLng(p.lat, p.lng),
        title: p.name,
        image: pinImage(maps, STATUS[p.status].pin, p.id === selectedId),
        zIndex: p.id === selectedId ? 10 : 1,
      })
      maps.event.addListener(marker, 'click', () => handlers.current.onSelect(p.id))
      return marker
    })
    return () => drawn.forEach((m) => m.setMap(null))
  }, [view, items, selectedId])

  // 고른 약국: 이름표를 띄우고 그쪽으로 옮긴다
  useEffect(() => {
    const picked = view && items.find((p) => p.id === selectedId)
    if (!picked) return undefined
    const position = new view.maps.LatLng(picked.lat, picked.lng)
    view.map.panTo(position)
    const overlay = new view.maps.CustomOverlay({
      map: view.map,
      position,
      content: labelNode(picked.name, 'rounded bg-slate-900 px-2 py-1 text-xs font-medium text-white shadow'),
      yAnchor: 2.9,
      zIndex: 11,
    })
    return () => overlay.setMap(null)
  }, [view, items, selectedId])

  return (
    <div className="relative h-full w-full">
      <div ref={boxRef} className="h-full w-full" />
      {!view && (
        <p className="absolute inset-0 flex items-center justify-center bg-slate-100 text-sm text-slate-500">지도를 불러오는 중…</p>
      )}
    </div>
  )
}
