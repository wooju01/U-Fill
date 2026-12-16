// 카카오맵 JavaScript SDK를 필요할 때 한 번만 불러온다.
// 키는 frontend/.env의 VITE_KAKAO_MAP_KEY (JavaScript 키). 비우면 지도 대신 간이 지도를 쓴다.
const KEY = import.meta.env.VITE_KAKAO_MAP_KEY ?? ''
const LOAD_TIMEOUT_MS = 10000

export const hasKakaoKey = Boolean(KEY)

let loading = null

// 성공하면 window.kakao.maps를 돌려준다. 키·도메인 등록이 잘못되면 실패한다
export function loadKakaoMaps() {
  loading ??= new Promise((resolve, reject) => {
    const script = document.createElement('script')
    const fail = () => {
      clearTimeout(timer)
      script.remove()
      loading = null // 다음에 다시 시도할 수 있게
      reject(new Error('카카오맵을 불러오지 못했어요.'))
    }
    const timer = setTimeout(fail, LOAD_TIMEOUT_MS)
    script.src = `https://dapi.kakao.com/v2/maps/sdk.js?appkey=${encodeURIComponent(KEY)}&libraries=services&autoload=false`
    script.onerror = fail
    script.onload = () => {
      if (!window.kakao?.maps?.load) return fail()
      window.kakao.maps.load(() => {
        clearTimeout(timer)
        resolve(window.kakao.maps)
      })
    }
    document.head.appendChild(script)
  })
  return loading
}

// 주소나 장소 이름 → {lat, lng, label}. 못 찾으면 null
export async function searchPlace(text) {
  const maps = await loadKakaoMaps()
  const { Geocoder, Places, Status } = maps.services
  const ask = (run) =>
    new Promise((resolve, reject) => {
      run((rows, status) => {
        if (status === Status.OK) resolve(rows[0])
        else if (status === Status.ZERO_RESULT) resolve(null)
        else reject(new Error('주소를 검색하지 못했어요. 잠시 뒤 다시 시도해 주세요.'))
      })
    })
  const found =
    (await ask((done) => new Geocoder().addressSearch(text, done))) ??
    (await ask((done) => new Places().keywordSearch(text, done)))
  return found && { lat: Number(found.y), lng: Number(found.x), label: found.place_name ?? found.address_name }
}
