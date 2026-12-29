import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Link } from 'react-router-dom'
import { ROUTES } from '../../constants/routes.js'
import { useNearbyPlaces } from '../../hooks/useNearbyPlaces.js'
import { currentPosition } from '../../utils/geolocation.js'
import { hasKakaoKey, loadKakaoMaps, searchPlace } from '../../utils/kakaoMap.js'
import { ErrorMessage } from '../common/Status.jsx'
import KakaoMap from './KakaoMap.jsx'
import PlaceModal from './PlaceModal.jsx'
import SimpleMap from './SimpleMap.jsx'
import { KINDS, RADIUS_OPTIONS, distanceText, groupPins } from './pharmacyFormat.js'

const ALL_KINDS = Object.keys(KINDS)

// 다른 화면(AI 채팅 등) 안에 넣는 작은 지도: 주변 약국·병원 핀을 보여 주고, 핀을 누르면 작은 정보창이 뜬다.
// place: 찾을 장소 이름('강남역'), 비우면 내 위치. kinds: ['pharmacy'] | ['hospital'] | 둘 다
// autoStart=false면 '지도 보기'를 눌러야 찾는다 (예전 대화를 다시 열 때 위치 권한을 묻거나 여러 지도를 한꺼번에 부르지 않게)
export default function PlaceMapCard({ place = '', kinds: wanted = ALL_KINDS, autoStart = true }) {
  // 부르는 쪽이 매번 새 배열을 넘겨도 핀을 다시 그리지 않게
  const kindKey = ALL_KINDS.filter((k) => wanted.includes(k)).join()
  const kinds = useMemo(() => kindKey.split(','), [kindKey])
  const [center, setCenter] = useState(null)
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState('')
  const [radius, setRadius] = useState(1000)
  const [selectedId, setSelectedId] = useState(null)
  const [mapFailed, setMapFailed] = useState(false)
  const cardRef = useRef(null)
  const turn = useRef(0) // 늦게 온 예전 위치를 버리기 위한 번호

  const useKakao = hasKakaoKey && !mapFailed
  const results = useNearbyPlaces({ center, kinds, radius, useKakao })

  const start = useCallback(async () => {
    const mine = ++turn.current
    const stale = () => mine !== turn.current
    setBusy(true)
    setNotice('')
    setCenter(null)
    setSelectedId(null)
    try {
      const found = place ? await locatePlace(place) : await currentPosition()
      if (!stale()) setCenter(found)
    } catch (e) {
      if (!stale()) setNotice(e.message)
    } finally {
      if (!stale()) setBusy(false)
    }
  }, [place])

  useEffect(() => {
    if (autoStart) start()
    return () => {
      turn.current += 1
    }
    // 처음 보일 때와 장소가 바뀔 때만 찾는다 (답이 끝난 뒤 autoStart가 바뀌어도 다시 찾지 않음)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [start])

  const all = useMemo(
    () =>
      kinds
        .flatMap((kind) => (results[kind]?.items ?? []).map((p) => ({ ...p, kind })))
        .sort((x, y) => x.distance_m - y.distance_m),
    [results, kinds],
  )
  const items = useMemo(() => all.filter((p) => p.distance_m <= radius), [all, radius])
  const closeModal = useCallback(() => setSelectedId(null), [])

  const names = kinds.map((k) => KINDS[k].label).join('·')
  const title = `${place || '내 위치'} 주변 ${names}`
  const loading = busy || (center && kinds.some((k) => !results[k]))
  const loaded = kinds.filter((k) => results[k]?.items)
  const selected = items.find((p) => p.id === selectedId)
  const selectedPin = selected && groupPins(items).find((pin) => pin.kind === selected.kind && pin.places.some((p) => p.id === selectedId))
  const sampleNames = loaded.filter((k) => results[k].is_sample).map((k) => KINDS[k].label)
  const openOnlyNames = loaded.filter((k) => results[k].open_only).map((k) => KINDS[k].label)
  const cutOff = loaded.filter((k) => results[k].truncated && radius > (results[k].items.at(-1)?.distance_m ?? 0))

  return (
    <section ref={cardRef} aria-label={title} className="my-2 overflow-hidden rounded-lg border border-slate-200 bg-white text-sm leading-normal">
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 px-3 py-2">
        <p className="font-semibold text-slate-900">📍 {title}</p>
        <Link to={ROUTES.pharmacies} className="text-xs text-emerald-700 hover:underline">
          약국/병원 찾기에서 보기 →
        </Link>
      </div>

      {!center && (
        <div className="space-y-2 border-t border-slate-100 px-3 py-3">
          {notice && <p className="rounded bg-amber-50 p-2 text-amber-800">{notice}</p>}
          {busy ? (
            <p className="text-slate-500">{place ? `'${place}'의 위치를 찾는 중…` : '내 위치를 확인하는 중…'}</p>
          ) : (
            <button type="button" onClick={start} className="rounded border border-emerald-600 px-3 py-1.5 font-medium text-emerald-700 hover:bg-emerald-50">
              {notice ? '다시 찾기' : '지도 보기'}
            </button>
          )}
        </div>
      )}

      {center && (
        <>
          {/* PC는 가로를 말풍선에 맞추고 세로 550px(사용자 결정), 좁은 화면은 지도가 화면을 다 덮지 않게 정사각형 */}
          <div className="relative aspect-square w-full border-y border-slate-200 lg:aspect-auto lg:h-[550px]">
            {useKakao ? (
              <KakaoMap center={center} items={items} selectedId={selectedId} onSelect={setSelectedId} onFail={() => setMapFailed(true)} wheelZoom={false} />
            ) : (
              <SimpleMap center={center} items={items} radius={radius} selectedId={selectedId} onSelect={setSelectedId} />
            )}
          </div>
          <div className="space-y-2 px-3 py-2">
            <div className="flex flex-wrap items-center gap-1.5">
              {RADIUS_OPTIONS.map((r) => (
                <button
                  key={r}
                  type="button"
                  aria-pressed={radius === r}
                  onClick={() => setRadius(r)}
                  className={`rounded-full border px-2.5 py-0.5 text-xs ${radius === r ? 'border-emerald-600 bg-emerald-50 text-emerald-800' : 'border-slate-300 text-slate-600'}`}
                >
                  {r < 1000 ? `${r}m` : `${r / 1000}km`}
                </button>
              ))}
              <span className="ml-auto text-xs text-slate-600">
                {loading ? '불러오는 중…' : loaded.map((k) => `${KINDS[k].label} ${items.filter((p) => p.kind === k).length}곳`).join(' · ')}
              </span>
            </div>
            {kinds.map((k) => (
              <ErrorMessage key={k} error={results[k]?.error} />
            ))}
            {!loading && loaded.length > 0 && items.length === 0 && (
              <p className="rounded bg-slate-100 p-2 text-slate-600">
                이 거리 안에는 {names}이 없어요.
                {all[0] && ` 가장 가까운 곳은 ${distanceText(all[0].distance_m)} 거리에 있어요.`}
              </p>
            )}
            {sampleNames.length > 0 && <p className="text-xs font-medium text-amber-800">{sampleNames.join('·')}은 실제가 아닌 예시 데이터예요.</p>}
            {openOnlyNames.length > 0 && <p className="text-xs text-amber-700">지역을 확인하지 못해 {openOnlyNames.join('·')}은 지금 문을 연 곳만 보여요.</p>}
            {cutOff.map((k) => (
              <p key={k} className="text-xs text-amber-700">
                {KINDS[k].label}이 많은 곳이라 가까운 {results[k].items.length}곳까지만 보여요.
              </p>
            ))}
            {center.rough > 0 && <p className="text-xs text-amber-700">위치가 {distanceText(Math.round(center.rough))}까지 다를 수 있어요.</p>}
            <p className="text-xs text-slate-500">
              핀을 누르면 자세한 정보가 보여요. 거리는 직선거리예요.
              {!useKakao && ' 지금은 방향과 거리만 보여 주는 간이 지도예요.'}
            </p>
          </div>
        </>
      )}

      {selected && (
        <PlaceModal
          key={selected.id}
          item={selected}
          places={selectedPin.places}
          isSample={results[selected.kind].is_sample}
          cardRef={cardRef}
          onSelect={setSelectedId}
          onClose={closeModal}
        />
      )}
    </section>
  )
}

// 장소 이름 → 좌표. 카카오맵이 없으면 이름으로는 찾을 수 없다
async function locatePlace(place) {
  const unavailable = '카카오맵을 쓸 수 없어 장소 이름으로 찾을 수 없어요.'
  if (!hasKakaoKey) throw new Error(unavailable)
  await loadKakaoMaps().catch(() => {
    throw new Error(unavailable)
  })
  const found = await searchPlace(place)
  if (!found) throw new Error(`'${place}'을(를) 찾지 못했어요. 역 이름이나 도로명 주소로 다시 물어봐 주세요.`)
  return found
}
