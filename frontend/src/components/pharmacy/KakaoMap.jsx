import { useEffect, useMemo, useRef, useState } from 'react'
import { loadKakaoMaps } from '../../utils/kakaoMap.js'
import { KINDS, groupPins, nextPlace, pickedText, pinColor, pinTitle } from './pharmacyFormat.js'

// 핀 그림: 글자(약·병)로 종류를, 색으로 영업 상태를, 작은 숫자로 같은 자리에 몇 곳인지 보여 준다
function pinImage(maps, pin, selected) {
  const scale = selected ? 1.4 : 1
  const count = pin.places.length
  const badgeX = pin.side < 0 ? 8 : 28 // 나란히 둔 옆 핀에 가리지 않는 쪽
  const badge =
    count > 1
      ? `<circle cx="${badgeX}" cy="8" r="7.5" fill="#0f172a" stroke="#fff"/><text x="${badgeX}" y="11.5" text-anchor="middle" font-family="sans-serif" font-size="${count > 99 ? 7 : 9}" font-weight="700" fill="#fff">${count}</text>`
      : ''
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${36 * scale}" height="${37 * scale}" viewBox="0 0 36 37"><g transform="translate(5 4)"><path d="M13 32C13 32 25 20 25 12.5A12 12 0 0 0 1 12.5C1 20 13 32 13 32Z" fill="${pinColor(pin)}" stroke="#fff" stroke-width="1.5"/><text x="13" y="17" text-anchor="middle" font-family="sans-serif" font-size="13" font-weight="700" fill="#fff">${KINDS[pin.kind].mark}</text></g>${badge}</svg>`
  return new maps.MarkerImage(`data:image/svg+xml,${encodeURIComponent(svg)}`, new maps.Size(36 * scale, 37 * scale), {
    offset: new maps.Point(18 * scale - pin.side * 12, 37 * scale),
  })
}

// 이름표·내 위치 점. 이름은 외부 자료라 HTML이 아닌 글자(textContent)로만 넣는다
function labelNode(text, className) {
  const node = document.createElement('div')
  node.className = className
  node.textContent = text
  return node
}

// 카카오맵. 불러오지 못하면 onFail을 불러 간이 지도로 바꾸게 한다
// wheelZoom=false면 휠·두 손가락 확대를 끄고 ＋/－ 버튼으로만 (스크롤되는 화면 안에 넣을 때 스크롤을 가로채지 않게)
export default function KakaoMap({ center, items, selectedId, onSelect, onFail, wheelZoom = true }) {
  const boxRef = useRef(null)
  const [view, setView] = useState(null) // {maps, map}
  const pins = useMemo(() => groupPins(items), [items])
  const handlers = useRef({})
  handlers.current = { onSelect, onFail }

  useEffect(() => {
    let alive = true
    loadKakaoMaps()
      .then((maps) => {
        if (!alive) return
        const map = new maps.Map(boxRef.current, { center: new maps.LatLng(center.lat, center.lng), level: 4 })
        map.setZoomable(wheelZoom)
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

  // 약국·병원 핀
  useEffect(() => {
    if (!view) return undefined
    const { maps, map } = view
    const drawn = pins.map((pin) => {
      const selected = pin.places.some((p) => p.id === selectedId)
      const marker = new maps.Marker({
        map,
        position: new maps.LatLng(pin.lat, pin.lng),
        title: pinTitle(pin),
        image: pinImage(maps, pin, selected),
        // 가까이 붙은 건물에서는 수가 적은 약국이 병원에 가리지 않게 위에 그린다
        zIndex: selected ? 10 : pin.kind === 'pharmacy' ? 2 : 1,
      })
      maps.event.addListener(marker, 'click', () => handlers.current.onSelect(nextPlace(pin, selectedId)))
      return marker
    })
    return () => drawn.forEach((m) => m.setMap(null))
  }, [view, pins, selectedId])

  // 고른 곳: 이름표를 띄우고 그쪽으로 옮긴다
  useEffect(() => {
    const picked = view && pins.find((pin) => pin.places.some((p) => p.id === selectedId))
    if (!picked) return undefined
    const position = new view.maps.LatLng(picked.lat, picked.lng)
    view.map.panTo(position)
    const overlay = new view.maps.CustomOverlay({
      map: view.map,
      position,
      content: labelNode(pickedText(picked, selectedId), 'rounded bg-slate-900 px-2 py-1 text-xs font-medium text-white shadow'),
      yAnchor: 3.2,
      zIndex: 11,
    })
    return () => overlay.setMap(null)
  }, [view, pins, selectedId])

  return (
    <div className="relative h-full w-full">
      <div ref={boxRef} className="h-full w-full" />
      {!view && (
        <p className="absolute inset-0 flex items-center justify-center bg-slate-100 text-sm text-slate-500">지도를 불러오는 중…</p>
      )}
    </div>
  )
}
