import { ENDPOINTS } from '../constants/endpoints.js'
import { ApiError, authHeaders, handleUnauthorized, request } from './client.js'

// F06 통합 검색. kind: human(사람 약) / animal(동물용 약) — 검색어를 공공 API에서도 실시간으로 찾는다
export const unifiedSearch = (q, kind, topK = 50) => request(ENDPOINTS.search, { params: { q, kind, top_k: topK } })

// F06 통합 검색 스트리밍: 공공 API(e약은요·DUR / 검역본부) 응답이 올 때마다 onEvent(이벤트)를 부른다.
// 이벤트: start, hits(stage: db|api|word|semantic, source), warning, error, done — 백엔드 routers/search.py 참고
export async function streamSearch(q, kind, onEvent, topK = 50) {
  const params = new URLSearchParams({ q, kind, top_k: topK })
  let res
  try {
    // 모든 API가 로그인 필수라 토큰을 붙인다
    res = await fetch(`${ENDPOINTS.searchStream}?${params}`, { headers: authHeaders() })
  } catch {
    throw new ApiError({ code: 'NETWORK_ERROR', message: '서버에 연결할 수 없습니다.', status: 0 })
  }
  if (!res.ok || !res.body) {
    const body = await res.json().catch(() => ({}))
    handleUnauthorized(res.status)
    throw new ApiError({ code: body.code ?? 'HTTP_ERROR', message: body.message ?? res.statusText, ...body })
  }
  // 한 줄에 JSON 하나 (NDJSON). 조각으로 도착하므로 줄바꿈까지 모아서 읽는다
  const reader = res.body.pipeThrough(new TextDecoderStream()).getReader()
  let buffer = ''
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    buffer += value
    const lines = buffer.split('\n')
    buffer = lines.pop()
    for (const line of lines) if (line.trim()) onEvent(JSON.parse(line))
  }
  if (buffer.trim()) onEvent(JSON.parse(buffer))
}
