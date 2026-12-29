import { ENDPOINTS } from '../constants/endpoints.js'
import { clearComboList } from '../hooks/comboList.js'
import { clearEnvelopeAnalysis } from '../hooks/envelopeAnalysis.js'
import { clearPillAnalysis } from '../hooks/pillAnalysis.js'
import { clearSearch } from '../hooks/searchCache.js'
import { clearChatPhotoCache } from './chat.js'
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
    // 같은 탭에서 다음 사람이 약 봉투·알약 사진 분석 결과·조합확인 목록·약 검색·채팅 사진을 보지 않게
    clearEnvelopeAnalysis()
    clearPillAnalysis()
    clearComboList()
    clearSearch()
    clearChatPhotoCache()
  }
}

export const signup = (data) => request(ENDPOINTS.auth.signup, { method: 'POST', json: data })

export async function login(data) {
  const body = await request(ENDPOINTS.auth.login, { method: 'POST', json: data })
  localStorage.setItem(TOKEN_KEY, body.access_token)
  // 로그인이 풀린 뒤 다른 사람이 같은 탭에서 로그인해도 앞사람 분석 결과·약 검색·채팅 사진이 보이지 않게
  clearEnvelopeAnalysis()
  clearPillAnalysis()
  clearComboList()
  clearSearch()
  clearChatPhotoCache()
  return body
}

export const fetchMe = () => request(ENDPOINTS.auth.me)

export const withdrawAccount = () => request(ENDPOINTS.auth.me, { method: 'DELETE' })
