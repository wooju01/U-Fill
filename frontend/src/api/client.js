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

// 저장된 로그인 토큰이 있으면 Authorization 헤더로 (fetch를 직접 쓰는 스트림 요청도 이것을 붙인다)
export function authHeaders() {
  const token = localStorage.getItem(TOKEN_KEY)
  return token ? { Authorization: `Bearer ${token}` } : {}
}

// 401이면 토큰을 지우고 로그인 화면으로 보낸다
export function handleUnauthorized(status) {
  if (status !== 401) return
  localStorage.removeItem(TOKEN_KEY)
  redirectToLogin()
}

export function redirectToLogin() {
  const next = window.location.pathname + window.location.search
  if (NO_REDIRECT_PATHS.includes(window.location.pathname)) return
  window.location.href = `/login?next=${encodeURIComponent(next)}`
}

// signal: AbortController.signal — 화면에서 요청을 끊을 때 (알약 사진 '분석 취소'). 끊으면 ABORTED 오류
export async function request(path, { method = 'GET', params, json, formData, signal } = {}) {
  const query = params ? `?${new URLSearchParams(params)}` : ''
  const options = { method, headers: {}, signal }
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
    if (signal?.aborted) throw new ApiError({ code: 'ABORTED', message: '요청을 취소했어요.', status: 0 })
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
    throw httpError(res, body)
  }
  return body
}

// 개발 서버(Vite)가 백엔드에 못 닿을 때 대신 돌려주는 상태 (백엔드가 꺼졌거나 다시 켜지는 중)
const GATEWAY_STATUSES = new Set([502, 503, 504])
const BACKEND_DOWN_MESSAGE = '백엔드 서버에 연결할 수 없어요. 다시 켜지는 중이면 잠시 뒤 다시 시도해 주세요.'

// 실패 응답 → ApiError. 백엔드가 보낸 표준 오류(code가 있음)는 그대로 쓰고,
// code가 없는 게이트웨이 오류('Bad Gateway')만 알아듣기 쉬운 말로 바꾼다
function httpError(res, body) {
  if (!body.code && GATEWAY_STATUSES.has(res.status)) {
    return new ApiError({ code: 'BACKEND_UNAVAILABLE', message: BACKEND_DOWN_MESSAGE, status: res.status })
  }
  return new ApiError({ code: body.code ?? 'HTTP_ERROR', message: body.message ?? res.statusText, ...body })
}

// 한 줄에 JSON 하나씩 오는 스트림(NDJSON)을 받는다. 줄마다 onLine(객체)을 부른다.
// 시작 전 오류(검증 실패 등)는 일반 오류 응답으로 오므로 ApiError로 바꾼다.
// 사진처럼 파일을 보내려면 json 대신 formData를 준다.
// signal: AbortController.signal — 화면에서 요청을 끊을 때 (약 봉투 '분석 취소'). 끊으면 ABORTED 오류
export async function requestStream(path, { json, formData, signal }, onLine) {
  const headers = formData ? authHeaders() : { 'Content-Type': 'application/json', ...authHeaders() }
  let res
  try {
    res = await fetch(path, { method: 'POST', headers, body: formData ?? JSON.stringify(json), signal })
  } catch {
    if (signal?.aborted) throw new ApiError({ code: 'ABORTED', message: '요청을 취소했어요.', status: 0 })
    throw new ApiError({ code: 'NETWORK_ERROR', message: '서버에 연결할 수 없습니다.', status: 0 })
  }
  if (!res.ok || !res.body) {
    const body = await res.json().catch(() => ({}))
    handleUnauthorized(res.status)
    throw httpError(res, body)
  }
  const reader = res.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  for (;;) {
    let chunk
    try {
      chunk = await reader.read()
    } catch (e) {
      if (signal?.aborted) throw new ApiError({ code: 'ABORTED', message: '요청을 취소했어요.', status: 0 })
      throw e
    }
    const { done, value } = chunk
    buffer += decoder.decode(value ?? new Uint8Array(), { stream: !done })
    const lines = buffer.split('\n')
    buffer = lines.pop() // 아직 덜 온 마지막 줄은 남겨 둔다
    for (const line of lines) if (line.trim()) onLine(JSON.parse(line))
    if (done) break
  }
  if (buffer.trim()) onLine(JSON.parse(buffer))
}
