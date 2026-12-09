import { ENDPOINTS } from '../constants/endpoints.js'
import { TOKEN_KEY, request } from './client.js'

// 로그인(로컬 ID/PW + JWT). 토큰은 localStorage에 저장한다.
export const getToken = () => localStorage.getItem(TOKEN_KEY)

export async function logout() {
  // 서버에 먼저 로그아웃을 알려 토큰을 폐기한다. 실패해도 토큰은 버린다.
  try {
    await request(ENDPOINTS.auth.logout, { method: 'POST' })
  } catch {
    // 네트워크 오류 등은 무시하고 아래에서 토큰을 지운다
  } finally {
    localStorage.removeItem(TOKEN_KEY)
  }
}

export const signup = (data) => request(ENDPOINTS.auth.signup, { method: 'POST', json: data })

export async function login(data) {
  const body = await request(ENDPOINTS.auth.login, { method: 'POST', json: data })
  localStorage.setItem(TOKEN_KEY, body.access_token)
  return body
}

export const fetchMe = () => request(ENDPOINTS.auth.me)
