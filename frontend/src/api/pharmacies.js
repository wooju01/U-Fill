import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// kind: 'pharmacy'(약국) | 'hospital'(병원). 두 API의 모양은 같다
const PATHS = {
  pharmacy: { nearby: ENDPOINTS.pharmaciesNearby, one: ENDPOINTS.pharmacyOne },
  hospital: { nearby: ENDPOINTS.hospitalsNearby, one: ENDPOINTS.hospitalOne },
}

// 가까운 약국·병원 (위치가 주소에 남지 않게 POST 본문으로 보낸다)
// areas: 위치 둘레의 [{sido, sigungu}]. 있으면 그 지역 전체에서 찾아 문 닫은 곳도 나오고, 없으면 지금 문 연 곳만(open_only)
export const findNearbyPlaces = (kind, { lat, lng }, areas = []) =>
  request(PATHS[kind].nearby, { method: 'POST', json: { lat, lng, areas } })

// 한 곳의 요일별 운영 시간 (병원은 진료과목도)
export const getPlaceDetail = (kind, id) => request(PATHS[kind].one(id))
