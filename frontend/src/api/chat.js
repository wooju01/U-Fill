import { ENDPOINTS } from '../constants/endpoints.js'
import { ApiError, request, requestStream } from './client.js'

// F07 AI 채팅 — 대화 기록은 서버에 저장하지 않으므로 지난 대화까지 매번 보낸다
// messages: [{ role: 'user' | 'assistant', content: string }, ...] (마지막은 user)
export const sendChat = (messages) => request(ENDPOINTS.chat, { method: 'POST', json: { messages } })

// 진행 상황(생각 중·도구 호출·결과)을 onEvent로 실시간 전달하고, 최종 답변(done의 response)을 돌려준다
// drugNames: 사진에서 확인한 약 이름들 (2개 이상이면 서버가 약마다 따로 찾는다)
export async function streamChat(messages, onEvent, drugNames = []) {
  let response = null
  const json = drugNames.length ? { messages, drug_names: drugNames } : { messages }
  await requestStream(ENDPOINTS.chatStream, { json }, (event) => {
    if (event.type === 'error') throw new ApiError(event.error)
    if (event.type === 'done') response = event.response
    else onEvent(event)
  })
  if (!response) throw new ApiError({ code: 'STREAM_ERROR', message: '답변을 끝까지 받지 못했습니다.', status: 0 })
  return response
}

// 사진(약 봉투·처방전·약 상자)에서 약 이름을 찾아 실제 약 이름인지 확인한다. 사진은 서버에 저장되지 않는다
export function findPhotoDrugs(image) {
  const formData = new FormData()
  formData.append('image', image, 'photo.jpg')
  return request(ENDPOINTS.chatPhoto, { method: 'POST', formData })
}
