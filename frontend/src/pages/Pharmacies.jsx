import { useEffect, useMemo, useRef, useState } from 'react'
import { findNearbyPlaces } from '../api'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import KakaoMap from '../components/pharmacy/KakaoMap.jsx'
import PharmacyCard from '../components/pharmacy/PharmacyCard.jsx'
import SimpleMap from '../components/pharmacy/SimpleMap.jsx'
import { KINDS, distanceText } from '../components/pharmacy/pharmacyFormat.js'
import { buttonClass, inputClass } from '../styles/classes.js'
import { areasAround, hasKakaoKey, loadKakaoMaps, searchPlace } from '../utils/kakaoMap.js'

const KIND_KEYS = Object.keys(KINDS)
const RADIUS_OPTIONS = [500, 1000, 2000, 5000]
// 카카오맵 키가 없으면 주소 검색을 할 수 없어 대신 고르는 곳
const PRESET_PLACES = [
  { label: '서울시청', lat: 37.5665, lng: 126.978 },
  { label: '강남역', lat: 37.4979, lng: 127.0276 },
  { label: '대전시청', lat: 36.3504, lng: 127.3845 },
  { label: '대구시청', lat: 35.8714, lng: 128.6014 },
  { label: '부산시청', lat: 35.1798, lng: 129.075 },
]
// 위치 오차가 이보다 크면 알린다 (데스크톱은 인터넷 주소로 어림잡아 크게 틀릴 수 있음)
const ROUGH_ACCURACY_M = 1000

const GEO_ERRORS = {
  1: '위치 권한이 꺼져 있어요. 주소창 왼쪽에서 위치를 허용하거나, 아래에서 위치를 직접 찾아 주세요.',
  2: '지금 위치를 알 수 없어요. 아래에서 위치를 직접 찾아 주세요.',
  3: '위치를 찾는 데 너무 오래 걸려요. 다시 누르거나, 아래에서 위치를 직접 찾아 주세요.',
}

function currentPosition() {
  return new Promise((resolve, reject) => {
    if (!navigator.geolocation) {
      reject(new Error(GEO_ERRORS[2]))
      return
    }
    navigator.geolocation.getCurrentPosition(
      ({ coords }) =>
        resolve({
          lat: coords.latitude,
          lng: coords.longitude,
          label: '내 위치',
          rough: coords.accuracy > ROUGH_ACCURACY_M ? coords.accuracy : 0,
        }),
      (e) => reject(new Error(GEO_ERRORS[e.code] ?? GEO_ERRORS[2])),
      { enableHighAccuracy: true, timeout: 10000, maximumAge: 60000 },
    )
  })
}

// F13 약국/병원 찾기: 내 위치(또는 찾은 주소) 주변 약국·병원을 지도와 목록으로. 고른 종류만 불러온다
export default function Pharmacies() {
  const [center, setCenter] = useState(null) // {lat, lng, label, rough}
  const [kinds, setKinds] = useState(KIND_KEYS) // 고른 종류 (둘 다 고를 수 있음)
  const [results, setResults] = useState({}) // 종류 → {items, is_sample, truncated} 또는 {error}
  const [busy, setBusy] = useState('') // 지금 하는 일
  const [notice, setNotice] = useState('') // 위치를 못 찾은 이유
  const [radius, setRadius] = useState(1000)
  const [openOnly, setOpenOnly] = useState(false)
  const [selectedId, setSelectedId] = useState(null)
  const [address, setAddress] = useState('')
  const [mapFailed, setMapFailed] = useState(false)
  const [area, setArea] = useState(null) // {center, keys, list}: 위치 둘레의 시·군·구 (카카오로 찾음, 못 찾으면 빈 목록)
  const turn = useRef(0) // 늦게 온 예전 위치를 버리기 위한 번호
  const asked = useRef({ area: null, kinds: new Set() }) // 이 지역 목록으로 이미 부른 종류

  // locate: 위치를 정하는 함수. 정해지면 아래 effect가 고른 종류를 불러온다
  async function search(locate, message) {
    const mine = ++turn.current
    const stale = () => mine !== turn.current
    setBusy(message)
    setNotice('')
    try {
      const place = await locate()
      if (stale()) return
      setCenter({ ...place }) // 같은 곳을 다시 눌러도 새로 불러오게
      setSelectedId(null)
    } catch (e) {
      if (!stale()) setNotice(e.message)
    } finally {
      if (!stale()) setBusy('')
    }
  }

  const useKakao = hasKakaoKey && !mapFailed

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

  const toggleKind = (kind) => setKinds((old) => KIND_KEYS.filter((k) => (k === kind) !== old.includes(k)))

  const searchHere = () => search(currentPosition, '내 위치를 확인하는 중…')

  function searchAddress(e) {
    e.preventDefault()
    const text = address.trim()
    if (!text) return
    search(async () => {
      await loadKakaoMaps().catch(() => {
        setMapFailed(true) // 주소 검색 대신 정해진 위치 버튼을 보여 준다
        throw new Error('카카오맵을 불러오지 못해 주소를 찾을 수 없어요. 정해진 위치로 찾아 주세요.')
      })
      const place = await searchPlace(text)
      if (!place) throw new Error(`'${text}'을(를) 찾지 못했어요. 도로명 주소나 역 이름으로 다시 찾아 보세요.`)
      return place
    }, '주소를 찾는 중…')
  }

  // 전에 위치를 허용했으면 누르지 않아도 바로 찾는다 (처음에는 버튼을 눌렀을 때만 권한을 묻는다)
  useEffect(() => {
    let alive = true
    navigator.permissions
      ?.query({ name: 'geolocation' })
      .then((p) => alive && p.state === 'granted' && searchHere())
      .catch(() => {})
    return () => {
      alive = false
      turn.current += 1
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // 고른 종류의 결과를 거리 순서로 섞는다
  const all = useMemo(
    () =>
      kinds
        .flatMap((kind) => (results[kind]?.items ?? []).map((p) => ({ ...p, kind })))
        .sort((x, y) => x.distance_m - y.distance_m),
    [results, kinds],
  )
  const items = useMemo(
    () => all.filter((p) => p.distance_m <= radius && (!openOnly || p.status === 'open')),
    [all, radius, openOnly],
  )
  const openOnlyKinds = kinds.filter((k) => results[k]?.open_only).map((k) => KINDS[k].label)
  const loading = Boolean(busy) || (center && kinds.some((k) => !results[k]))
  const names = kinds.map((k) => KINDS[k].label).join('·')
  const sampleNames = kinds.filter((k) => results[k]?.is_sample).map((k) => KINDS[k].label)
  const nearest = all[0]

  return (
    <div>
      <PageTitle feature="F13">약국/병원 찾기</PageTitle>

      <div className="mb-4 space-y-3 rounded-lg border border-slate-200 bg-white p-4">
        <fieldset className="flex flex-wrap items-center gap-2 text-sm">
          <legend className="sr-only">찾을 곳</legend>
          {KIND_KEYS.map((k) => (
            <label
              key={k}
              className={`flex cursor-pointer items-center gap-2 rounded-full border px-4 py-1.5 font-medium ${kinds.includes(k) ? 'border-emerald-600 bg-emerald-50 text-emerald-800' : 'border-slate-300 text-slate-600'}`}
            >
              <input type="checkbox" checked={kinds.includes(k)} onChange={() => toggleKind(k)} className="accent-emerald-600" />
              {KINDS[k].label}
            </label>
          ))}
          <span className="text-xs text-slate-500">{kinds.length ? '둘 다 고를 수 있어요.' : '약국이나 병원을 하나 이상 골라 주세요.'}</span>
        </fieldset>
        <div className="flex flex-wrap items-center gap-2">
          <button type="button" onClick={searchHere} disabled={Boolean(busy) || !kinds.length} className={buttonClass}>
            내 주변에서 찾기
          </button>
          {useKakao ? (
            <form onSubmit={searchAddress} className="flex w-full min-w-0 gap-2 sm:w-auto sm:flex-1">
              <input
                value={address}
                onChange={(e) => setAddress(e.target.value)}
                placeholder="주소나 장소로 찾기 (예: 강남역)"
                aria-label="주소나 장소"
                className={`${inputClass} min-w-0 flex-1`}
              />
              <button disabled={Boolean(busy) || !address.trim()} className="shrink-0 rounded border border-slate-300 px-3 py-2 text-sm hover:bg-slate-50 disabled:opacity-50">
                찾기
              </button>
            </form>
          ) : (
            <div className="flex flex-wrap items-center gap-1 text-sm text-slate-600">
              다른 곳:
              {PRESET_PLACES.map((p) => (
                <button key={p.label} type="button" disabled={Boolean(busy)} onClick={() => search(async () => p, '')} className="rounded border border-slate-300 px-2 py-1 hover:bg-slate-50 disabled:opacity-50">
                  {p.label}
                </button>
              ))}
            </div>
          )}
        </div>
        <p className="text-xs text-slate-500">
          위치는 저장하지 않아요. 주변 약국·병원은 위치 둘레의 시·군·구 이름으로 국립중앙의료원에서 받아 거리를 직접 재요
          (지역을 모를 때만 약 100m 단위로 줄인 좌표를 보내요).
          {useKakao && ' 지도를 그리고 주소·지역을 찾을 때는 보는 위치와 검색한 주소가 카카오에 전달돼요.'}
        </p>
        {notice && <p className="rounded bg-amber-50 p-3 text-sm text-amber-800">{notice}</p>}
      </div>

      {sampleNames.length > 0 && (
        <p className="mb-4 rounded border border-amber-300 bg-amber-50 p-3 text-sm font-medium text-amber-900">
          {sampleNames.join('·')}은 실제가 아닌 예시 데이터예요. 공공데이터포털에서 {sampleNames.includes('약국') && '‘전국 약국 정보 조회 서비스’'}
          {sampleNames.length > 1 && '와 '}
          {sampleNames.includes('병원') && '‘전국 병·의원 찾기 서비스’'} 활용신청을 마치면 실제 정보가 보여요.
        </p>
      )}
      {loading && <Loading />}
      {kinds.map((k) => (
        <ErrorMessage key={k} error={results[k]?.error} />
      ))}

      {center && (
        <div className="mt-4 grid gap-4 lg:grid-cols-[3fr_2fr]">
          <div>
            <div className="h-80 overflow-hidden rounded-lg border border-slate-200 lg:h-[36rem]">
              {useKakao ? (
                <KakaoMap center={center} items={items} selectedId={selectedId} onSelect={setSelectedId} onFail={() => setMapFailed(true)} />
              ) : (
                <SimpleMap center={center} items={items} radius={radius} selectedId={selectedId} onSelect={setSelectedId} />
              )}
            </div>
            {!useKakao && (
              <p className="mt-2 text-xs text-slate-500">
                {mapFailed
                  ? '카카오맵을 불러오지 못해 방향과 거리만 보여 주는 간이 지도를 대신 보여 드려요. JavaScript 키와 등록한 도메인을 확인해 주세요.'
                  : '방향과 거리만 보여 주는 간이 지도예요. 카카오맵 JavaScript 키(VITE_KAKAO_MAP_KEY)를 넣으면 실제 지도가 보여요.'}
              </p>
            )}
          </div>

          <section aria-label="약국·병원 목록" className="min-w-0">
            <p className="text-sm text-slate-600">
              <b className="text-slate-900">{center.label}</b> 주변{' '}
              {kinds.filter((k) => results[k]?.items).map((k) => `${KINDS[k].label} ${items.filter((p) => p.kind === k).length}곳`).join(' · ')}
            </p>
            {openOnlyKinds.length > 0 && (
              <p className="mt-1 text-xs text-amber-700">
                지역을 확인하지 못해 {openOnlyKinds.join('·')}은 지금 문을 연 곳만 보여요. 문 닫은 곳은 목록에 없어요.
              </p>
            )}
            {center.rough > 0 && (
              <p className="mt-1 text-xs text-amber-700">위치가 {distanceText(Math.round(center.rough))}까지 다를 수 있어요. 다르면 다른 위치로 찾아 주세요.</p>
            )}
            <div className="my-3 flex flex-wrap items-center gap-2 text-sm">
              {RADIUS_OPTIONS.map((r) => (
                <button
                  key={r}
                  type="button"
                  aria-pressed={radius === r}
                  onClick={() => setRadius(r)}
                  className={`rounded-full border px-3 py-1 ${radius === r ? 'border-emerald-600 bg-emerald-50 text-emerald-800' : 'border-slate-300 text-slate-600'}`}
                >
                  {r < 1000 ? `${r}m` : `${r / 1000}km`}
                </button>
              ))}
              <label className="ml-auto flex items-center gap-1.5">
                <input type="checkbox" checked={openOnly} onChange={(e) => setOpenOnly(e.target.checked)} />
                지금 연 곳만
              </label>
            </div>
            {!loading && kinds.some((k) => results[k]?.items) && items.length === 0 && (
              <p className="rounded bg-slate-100 p-4 text-sm text-slate-600">
                조건에 맞는 {names}이 없어요.
                {nearest && ` 가장 가까운 곳은 ${distanceText(nearest.distance_m)} 거리에 있어요.`}
              </p>
            )}
            {kinds.map((k) => {
              const last = results[k]?.truncated && results[k].items.at(-1)
              return last && radius > last.distance_m ? (
                <p key={k} className="mb-2 text-xs text-amber-700">
                  {KINDS[k].label}이 많은 곳이라 가까운 {results[k].items.length}곳({distanceText(last.distance_m)} 안)까지만 보여요.
                </p>
              ) : null
            })}
            <ul className="relative max-h-[32rem] space-y-2 overflow-y-auto">
              {items.map((p) => (
                <PharmacyCard key={p.id} item={p} selected={p.id === selectedId} isSample={results[p.kind].is_sample} onSelect={setSelectedId} />
              ))}
            </ul>
            <p className="mt-3 text-xs text-slate-500">
              거리는 직선거리예요. 운영·진료 시간은 실제와 다를 수 있으니 공휴일이나 늦은 시간에는 전화로 확인하고 가세요.
              {kinds.some((k) => results[k]?.is_sample === false) && ' 자료: 국립중앙의료원'}
            </p>
          </section>
        </div>
      )}
    </div>
  )
}
