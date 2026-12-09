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

export async function request(path, { method = 'GET', params, json, formData } = {}) {
  const query = params ? `?${new URLSearchParams(params)}` : ''
  const options = { method, headers: {} }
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
  const body = await res.json().catch(() => ({}))
  if (!res.ok) {
    throw new ApiError({ code: body.code ?? 'HTTP_ERROR', message: body.message ?? res.statusText, ...body })
  }
  return body
}

// 한 줄에 JSON 하나씩 오는 스트림(NDJSON)을 받는다. 줄마다 onLine(객체)을 부른다.
// 시작 전 오류(검증 실패 등)는 일반 오류 응답으로 오므로 ApiError로 바꾼다.
export async function requestStream(path, { json }, onLine) {
  let res
  try {
    res = await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(json) })
  } catch {
    throw new ApiError({ code: 'NETWORK_ERROR', message: '서버에 연결할 수 없습니다.', status: 0 })
  }
  if (!res.ok || !res.body) {
    const body = await res.json().catch(() => ({}))
    throw new ApiError({ code: body.code ?? 'HTTP_ERROR', message: body.message ?? res.statusText, ...body })
  }
  const reader = res.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  for (;;) {
    const { done, value } = await reader.read()
    buffer += decoder.decode(value ?? new Uint8Array(), { stream: !done })
    const lines = buffer.split('\n')
    buffer = lines.pop() // 아직 덜 온 마지막 줄은 남겨 둔다
    for (const line of lines) if (line.trim()) onLine(JSON.parse(line))
    if (done) break
  }
  if (buffer.trim()) onLine(JSON.parse(buffer))
}
