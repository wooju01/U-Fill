import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// 가까운 약국 (위치가 주소에 남지 않게 POST 본문으로 보낸다)
export const findNearbyPharmacies = ({ lat, lng }) =>
  request(ENDPOINTS.pharmaciesNearby, { method: 'POST', json: { lat, lng } })

// 약국 한 곳의 요일별 운영 시간
export const getPharmacyDetail = (id) => request(ENDPOINTS.pharmacyOne(id))
