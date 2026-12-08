import { ENDPOINTS } from '../constants/endpoints.js'
import { request } from './client.js'

// F07 AI 채팅 — 대화 기록은 서버에 저장하지 않으므로 지난 대화까지 매번 보낸다
// messages: [{ role: 'user' | 'assistant', content: string }, ...] (마지막은 user)
export const sendChat = (messages) => request(ENDPOINTS.chat, { method: 'POST', json: { messages } })
