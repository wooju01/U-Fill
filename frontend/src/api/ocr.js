import { ENDPOINTS } from '../constants/endpoints.js'
import { ApiError, request, requestStream } from './client.js'

// F05 약 봉투 사진 분석
export function analyzeEnvelope(file) {
  const formData = new FormData()
  formData.append('image', file)
  return request(ENDPOINTS.ocrEnvelope, { method: 'POST', formData })
}

// F05 약 봉투 사진 분석 — 진행 상황을 받으면서. onProgress({type:'step', step} | {type:'lines', count} | {type:'search', names, count})를 부르고,
// 마지막에 결과를 돌려준다(오류면 ApiError). 읽은 글자 전체는 결과에만 들어 있다(개인정보 때문에 중간에는 오지 않음)
export async function analyzeEnvelopeStream(file, onProgress, signal) {
  const formData = new FormData()
  formData.append('image', file)
  let result = null
  let error = null
  await requestStream(ENDPOINTS.ocrEnvelopeStream, { formData, signal }, (event) => {
    if (event.type === 'done') result = event.result
    else if (event.type === 'error') error = event.error
    else onProgress(event)
  })
  if (error) throw new ApiError(error)
  if (!result) throw new ApiError({ code: 'STREAM_ENDED', message: '분석 결과를 받지 못했어요. 다시 시도해 주세요.', status: 0 })
  return result
}

// F05 분석 결과에서 직접 고친 약 이름을 사진 분석과 같은 기준으로 다시 찾는다 (공공 API까지, 최대 60초 안팎)
// → {name, verified, suggestions, suggestion_units, not_found, cancelled, cancelled_date, lookup_failed}
export const checkEnvelopeName = (name) => request(ENDPOINTS.ocrEnvelopeCheckName, { method: 'POST', json: { name } })
