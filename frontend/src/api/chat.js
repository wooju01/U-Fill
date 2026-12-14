import { ENDPOINTS } from '../constants/endpoints.js'
import { ApiError, TOKEN_KEY, handleUnauthorized, request, requestStream } from './client.js'

// ---------- 대화 기록 (내 계정에 저장, 다른 기기에서 로그인해도 같은 대화) ----------
export const listConversations = () => request(ENDPOINTS.chatConversations)
export const getConversation = (id) => request(`${ENDPOINTS.chatConversations}/${id}`)
export const deleteConversation = (id) => request(`${ENDPOINTS.chatConversations}/${id}`, { method: 'DELETE' })
// 대화 제목 바꾸기 (처음에는 첫 질문이 제목). 목록 순서는 그대로
export const renameConversation = (id, title) =>
  request(`${ENDPOINTS.chatConversations}/${id}`, { method: 'PATCH', json: { title } })
// 고를 수 있는 채팅 모델 { models: [{ id, label, available }], default }
export const listChatModels = () => request(ENDPOINTS.chatModels)

// ---------- WebSocket 채팅 ----------
// 질문하면 서버가 연결과 상관없이 답을 끝까지 만들어 대화 기록에 저장한다.
// 새로고침·연결 끊김 뒤에는 resumeChat으로 받은 곳(seq)부터 다시 받는다.

function socketUrl() {
  const scheme = window.location.protocol === 'https:' ? 'wss' : 'ws'
  return `${scheme}://${window.location.host}${ENDPOINTS.chatWs}`
}

// 연결이 답을 다 받기 전에 끊겼을 때의 오류 코드 (화면은 이어받기를 시도한다)
export const SOCKET_CLOSED = 'SOCKET_CLOSED'
// 화면이 스스로 연결을 닫았을 때 (다른 대화로 옮김). 답은 서버에서 계속 만들어진다
export const SOCKET_ABORTED = 'SOCKET_ABORTED'

// WebSocket 하나를 열어 로그인하고 first를 보낸 뒤, 끝(done·stored·error)까지 받는다.
// onMessage(event)가 무엇이든 돌려주면 그 값으로 끝낸다. signal(AbortSignal)로 중간에 닫을 수 있다.
function runSocket(first, onMessage, signal) {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(new ApiError({ code: SOCKET_ABORTED, message: '연결을 닫았어요.', status: 0 }))
      return
    }
    let settled = false
    const finish = (fn, value) => {
      if (settled) return
      settled = true
      ws.close()
      fn(value)
    }
    let ws
    try {
      ws = new WebSocket(socketUrl())
    } catch {
      reject(new ApiError({ code: 'NETWORK_ERROR', message: '서버에 연결할 수 없습니다.', status: 0 }))
      return
    }
    signal?.addEventListener('abort', () =>
      finish(reject, new ApiError({ code: SOCKET_ABORTED, message: '연결을 닫았어요.', status: 0 })),
    )
    // 브라우저 WebSocket은 헤더를 못 붙여 첫 메시지로 토큰을 보낸다
    ws.onopen = () => ws.send(JSON.stringify({ type: 'auth', token: localStorage.getItem(TOKEN_KEY) ?? '' }))
    ws.onmessage = (e) => {
      if (settled) return // 닫은 뒤에 도착한 메시지는 버린다
      const event = JSON.parse(e.data)
      if (event.type === 'ready') return ws.send(JSON.stringify(first))
      if (event.type === 'ping' || event.type === 'pong') return
      if (event.type === 'error') {
        handleUnauthorized(event.error?.status)
        return finish(reject, new ApiError(event.error ?? { code: 'ERROR', message: event.message, status: 0 }))
      }
      try {
        const result = onMessage(event)
        if (result !== undefined) finish(resolve, result)
      } catch (err) {
        finish(reject, err)
      }
    }
    ws.onclose = () =>
      finish(reject, new ApiError({ code: SOCKET_CLOSED, message: '서버와 연결이 끊겼어요.', status: 0 }))
  })
}

// 질문한다. onStarted({ conversation_id, message_id }): 서버가 질문을 저장했을 때 (대화방이 없었으면 새로 만든 번호)
// onEvent(event): 진행 상황 (event.seq: 0부터 순번, 이어받기에 씀). 끝나면 최종 답(ChatResponse)을 돌려준다
export function askChat({ conversationId, content, drugNames = [], model = null }, onStarted, onEvent, signal) {
  const first = { type: 'ask', content, conversation_id: conversationId ?? null }
  if (drugNames.length) first.drug_names = drugNames
  if (model) first.model = model // 비우면 서버 기본 모델
  return runSocket(first, (event) => {
    if (event.type === 'started') return void onStarted(event)
    if (event.type === 'done') return { response: event.response }
    onEvent(event)
  }, signal)
}

// 만드는 중이던 답을 fromSeq번째 진행 상황부터 다시 받는다.
// 끝나면 { response } (최종 답) 또는 { stored } (서버 메모리에 작업이 없어 대화 기록에서 읽은 답)
export function resumeChat(messageId, fromSeq, onEvent, signal) {
  return runSocket({ type: 'resume', message_id: messageId, from_seq: fromSeq }, (event) => {
    if (event.type === 'stored') return { stored: event.message }
    if (event.type === 'done') return { response: event.response }
    onEvent(event)
  }, signal)
}

// ---------- HTTP 채팅 (대화를 저장하지 않음 — 화면은 WebSocket을 쓴다) ----------
// messages: [{ role: 'user' | 'assistant', content: string }, ...] (마지막은 user)
export const sendChat = (messages) => request(ENDPOINTS.chat, { method: 'POST', json: { messages } })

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
// 확인 카드는 서버가 대화 기록에 남긴다 (conversationId가 없으면 새 대화방). 사진 원본은 남기지 않음
export function findPhotoDrugs(image, { question = '', conversationId = null } = {}) {
  const formData = new FormData()
  formData.append('image', image, 'photo.jpg')
  formData.append('question', question)
  if (conversationId) formData.append('conversation_id', String(conversationId))
  return request(ENDPOINTS.chatPhoto, { method: 'POST', formData })
}

// 사진 카드에서 한 일 (used: 고른 약으로 질문함, added: 내 정보에 추가함)
export const markPhotoCard = (messageId, mark) => request(ENDPOINTS.chatPhotoCard(messageId), { method: 'PATCH', json: mark })
