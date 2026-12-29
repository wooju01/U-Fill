import { useEffect, useRef, useState } from 'react'
import { findNearbyPlaces } from '../api'
import { areasAround } from '../utils/kakaoMap.js'

// 위치 주변의 약국·병원을 종류별로 불러온다 (약국/병원 찾기 화면과 지도 카드가 같이 씀).
// center: {lat, lng} 또는 null, kinds: 고른 종류, 결과: 종류 → {items, is_sample, truncated, open_only} 또는 {error}
export function useNearbyPlaces({ center, kinds, radius, useKakao }) {
  const [results, setResults] = useState({})
  const [area, setArea] = useState(null) // {center, keys, list}: 위치 둘레의 시·군·구 (카카오로 찾음, 못 찾으면 빈 목록)
  const asked = useRef({ area: null, kinds: new Set() }) // 이 지역 목록으로 이미 부른 종류

  // 위치·반경이 정해지면 둘레의 시·군·구를 찾는다. 국립중앙의료원의 위치 조회는 지금 문 연 곳만 주므로,
  // 시·군·구 목록을 받아 거리를 직접 재야 문 닫은 곳까지 나온다. 반경을 줄였거나 이미 받은 지역 안이면 다시 부르지 않는다
  useEffect(() => {
    if (!center) return undefined
    let alive = true
    const done = (list) =>
      alive &&
      setArea((old) => {
        const keys = list.map((a) => `${a.sido} ${a.sigungu}`)
        if (old?.center === center && keys.every((k) => old.keys.includes(k))) return old
        return { center, keys, list }
      })
    if (useKakao) areasAround(center, radius).then(done, () => done([]))
    else done([])
    return () => {
      alive = false
    }
  }, [center, radius, useKakao])

  // 지역이 정해지거나 종류를 새로 고르면, 아직 부르지 않은 종류만 부른다. 한쪽이 실패해도 다른 쪽은 보여 준다
  useEffect(() => {
    if (!center) return
    if (area?.center !== center) {
      // 새 위치의 지역을 찾는 중: 예전 위치 결과는 지운다
      if (asked.current.area?.center !== center) setResults({})
      return
    }
    if (asked.current.area !== area) {
      asked.current = { area, kinds: new Set() }
      setResults({})
    }
    const mine = asked.current
    for (const kind of kinds) {
      if (mine.kinds.has(kind)) continue
      mine.kinds.add(kind)
      findNearbyPlaces(kind, center, area.list)
        .catch((error) => {
          mine.kinds.delete(kind) // 다시 고르거나 다시 찾으면 또 부른다
          return { error }
        })
        .then((body) => asked.current === mine && setResults((old) => ({ ...old, [kind]: body })))
    }
  }, [center, area, kinds])

  return results
}
