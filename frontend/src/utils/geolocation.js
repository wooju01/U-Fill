// 위치 오차가 이보다 크면 알린다 (데스크톱은 인터넷 주소로 어림잡아 크게 틀릴 수 있음)
const ROUGH_ACCURACY_M = 1000

const GEO_ERRORS = {
  1: '위치 권한이 꺼져 있어요. 주소창 왼쪽에서 위치를 허용한 뒤 다시 찾아 주세요.',
  2: '지금 위치를 알 수 없어요.',
  3: '위치를 찾는 데 너무 오래 걸려요. 다시 찾아 주세요.',
}

// 브라우저의 지금 위치 → {lat, lng, label, rough}. 실패하면 화면에 그대로 보여 줄 이유를 담아 던진다
export function currentPosition() {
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
