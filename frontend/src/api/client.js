// 공통 fetch 래퍼. 오류 응답 {code, message, status, request_id, details}를 ApiError로 바꾼다.
export class ApiError extends Error {
  constructor(body) {
    super(body.message)
    this.code = body.code
    this.status = body.status
    this.requestId = body.request_id
    this.details = body.details
  }
}

// 로그인 토큰 저장 키. auth.js와 함께 쓴다.
export const TOKEN_KEY = 'ufill_token'
// 갱신된 토큰을 담는 응답 헤더 (백엔드 current_user_dep과 같은 이름)
const REFRESHED_TOKEN_HEADER = 'X-Access-Token'
// 401이어도 로그인 화면으로 보내지 않는 경로 (무한 이동 방지)
const NO_REDIRECT_PATHS = ['/login', '/signup']

export function redirectToLogin() {
  const next = window.location.pathname + window.location.search
  if (NO_REDIRECT_PATHS.includes(window.location.pathname)) return
  window.location.href = `/login?next=${encodeURIComponent(next)}`
}

export async function request(path, { method = 'GET', params, json, formData } = {}) {
  const query = params ? `?${new URLSearchParams(params)}` : ''
  const options = { method, headers: {} }
  // 저장된 토큰이 있으면 매 요청에 자동으로 붙인다
  const token = localStorage.getItem(TOKEN_KEY)
  if (token) options.headers['Authorization'] = `Bearer ${token}`
  if (json !== undefined) {
    options.headers['Content-Type'] = 'application/json'
    options.body = JSON.stringify(json)
  } else if (formData) {
    options.body = formData
  }

  let res
  try {
    res = await fetch(`${path}${query}`, options)
  } catch {
    throw new ApiError({ code: 'NETWORK_ERROR', message: '서버에 연결할 수 없습니다.', status: 0 })
  }
  // 접속할 때마다 서버가 보내주는 갱신 토큰이 있으면 저장한다 (슬라이딩 세션)
  const refreshed = res.headers.get(REFRESHED_TOKEN_HEADER)
  if (refreshed) localStorage.setItem(TOKEN_KEY, refreshed)
  const body = await res.json().catch(() => ({}))
  if (!res.ok) {
    // 토큰이 없거나 만료됐으면 로그인 화면으로 보낸다
    if (res.status === 401) {
      localStorage.removeItem(TOKEN_KEY)
      redirectToLogin()
    }
    throw new ApiError({ code: body.code ?? 'HTTP_ERROR', message: body.message ?? res.statusText, ...body })
  }
  return body
}
