import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// 관리자 전용: 가입 신청 목록·승인·거절. 일반 사용자가 부르면 403이다.
export const listSignupRequests = (status = 'pending') =>
  request(`${ENDPOINTS.admin.users}?status=${encodeURIComponent(status)}`)

export const approveSignup = (id) =>
  request(ENDPOINTS.admin.approve(id), { method: 'POST' })

export const rejectSignup = (id) =>
  request(ENDPOINTS.admin.reject(id), { method: 'POST' })
