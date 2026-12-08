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
