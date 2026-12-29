import { ENDPOINTS } from '../constants/endpoints.js'
import { ApiError, TOKEN_KEY, authHeaders, handleUnauthorized, request, requestStream } from './client.js'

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

// 사진(약 봉투·처방전·약 상자)에서 약 이름을 찾아 실제 약 이름인지 확인한다
// 확인 카드와 보기용으로 줄인 사진은 서버가 대화 기록에 남긴다 (conversationId가 없으면 새 대화방). 사진 원본은 남기지 않음
export function findPhotoDrugs(image, { question = '', conversationId = null } = {}) {
  const formData = new FormData()
  formData.append('image', image, 'photo.jpg')
  formData.append('question', question)
  if (conversationId) formData.append('conversation_id', String(conversationId))
  return request(ENDPOINTS.chatPhoto, { method: 'POST', formData })
}

// 약 봉투 모달(2026-12-28)에서 '이 약으로 질문하기'를 누르면: 사진과 찾은 약 목록을 대화에 남긴다 (질문은 이어서 askChat으로)
// card: { drugs: [{ name, amount, unit, times_per_day, days, timing }], dispense_date }. image는 없어도 된다 (새로고침해서 사진이 사라짐)
export function recordEnvelope(image, card, { question = '', conversationId = null } = {}) {
  const formData = new FormData()
  formData.append('card', JSON.stringify(card))
  if (image) formData.append('image', image, 'photo.jpg')
  formData.append('question', question)
  if (conversationId) formData.append('conversation_id', String(conversationId))
  return request(ENDPOINTS.chatEnvelopeRecord, { method: 'POST', formData })
}

// 사진 카드에서 한 일 (used: 고른 약으로 질문함, added: 내 정보에 추가함)
export const markPhotoCard = (messageId, mark) => request(ENDPOINTS.chatPhotoCard(messageId), { method: 'PATCH', json: mark })

// ---------- 대화에 남긴 사진 (화면 메모리 캐시) ----------
// 한 번 받은 사진은 탭을 닫기 전까지 기억해 대화를 오갈 때 다시 받지 않는다 (사진은 저장된 뒤 바뀌지 않음).
// 브라우저 캐시·localStorage는 디스크에 남아(공용 PC) 쓰지 않고, 탭 메모리의 blob 주소로만 둔다.
// 최근 본 PHOTO_CACHE_MAX장까지, 넘으면 가장 오래 안 본 것부터 지운다. 사진은 서버가 긴 쪽 1600px로 줄여 둬 한 장 수백 KB
const PHOTO_CACHE_MAX = 30
const photoCache = new Map() // 사용자 말 번호 → { url, conversationId } (Map 순서 = 오래 안 본 순)
const photoLoading = new Map() // 받는 중인 사진 (같은 사진을 두 번 받지 않게)
let photoGeneration = 0 // 캐시를 비우면 올림 — 비우기 전에 출발한 요청 결과는 버린다 (다음 사람에게 보이지 않게)

function rememberPhoto(messageId, entry) {
  photoCache.set(messageId, entry)
  while (photoCache.size > PHOTO_CACHE_MAX) {
    const [oldest, { url }] = photoCache.entries().next().value
    photoCache.delete(oldest)
    URL.revokeObjectURL(url)
  }
}

async function downloadPhoto(messageId) {
  let res
  try {
    res = await fetch(ENDPOINTS.chatPhotoImage(messageId), { headers: authHeaders(), cache: 'no-store' })
  } catch {
    return null
  }
  handleUnauthorized(res.status)
  if (!res.ok) return null
  return URL.createObjectURL(await res.blob())
}

// 대화에 남긴 사진의 화면용 주소(blob:). <img src>는 로그인 토큰을 못 붙여서 fetch로 받는다
// 주소는 캐시가 갖고 있으니 쓰는 쪽에서 revoke하지 않는다. 없거나(지운 사진) 남의 사진이면 null
export function fetchChatPhoto(messageId, conversationId = null) {
  const hit = photoCache.get(messageId)
  if (hit) {
    photoCache.delete(messageId) // 맨 뒤(최근 본 것)로 옮긴다
    photoCache.set(messageId, hit)
    return Promise.resolve(hit.url)
  }
  if (photoLoading.has(messageId)) return photoLoading.get(messageId)
  const generation = photoGeneration
  const loading = downloadPhoto(messageId).then((url) => {
    photoLoading.delete(messageId)
    if (!url) return null
    if (generation !== photoGeneration) {
      URL.revokeObjectURL(url)
      return null
    }
    rememberPhoto(messageId, { url, conversationId })
    return url
  })
  photoLoading.set(messageId, loading)
  return loading
}

// 대화를 지우면 그 대화의 사진도 메모리에서 지운다
export function forgetChatPhotos(conversationId) {
  for (const [messageId, { url, conversationId: cid }] of photoCache) {
    if (cid !== conversationId) continue
    photoCache.delete(messageId)
    URL.revokeObjectURL(url)
  }
}

// 로그인·로그아웃·탈퇴·동의 철회 때 모두 지운다 (같은 탭의 다음 사람에게 보이지 않게)
export function clearChatPhotoCache() {
  photoGeneration += 1
  for (const { url } of photoCache.values()) URL.revokeObjectURL(url)
  photoCache.clear()
  photoLoading.clear()
}
