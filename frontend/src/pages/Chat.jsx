import { useEffect, useRef, useState } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'
import {
  SOCKET_ABORTED,
  SOCKET_CLOSED,
  HEALTH_INFO_CONSENT,
  agreeConsent,
  askChat,
  deleteConversation,
  renameConversation,
  findPhotoDrugs,
  forgetChatPhotos,
  markPhotoCard,
  getConsent,
  getConversation,
  listChatModels,
  listConversations,
  resumeChat,
} from '../api'
import ChatComposer from '../components/chat/ChatComposer.jsx'
import ConsentDialog from '../components/chat/ConsentDialog.jsx'
import ConversationList from '../components/chat/ConversationList.jsx'
import MessageBubble from '../components/chat/MessageBubble.jsx'
import ModelPicker from '../components/chat/ModelPicker.jsx'
import { ErrorMessage } from '../components/common/Status.jsx'
import { fitUploadLimit, toJpegIfHeic } from '../utils/image.js'
import Icon from '../components/common/Icon.jsx'
import ThemeToggle from '../components/common/ThemeToggle.jsx'

// 지금 보고 있던 대화방 번호 (새로고침해도 같은 대화를 연다). 대화 내용은 서버(내 계정)에 있다
const CURRENT_KEY = 'ufill_chat_current'
// 고른 AI 모델 (새로고침해도 유지). 서버 목록에 없거나 쓸 수 없게 되면 서버 기본 모델로 돌아간다
const MODEL_KEY = 'ufill_chat_model'
// 연결이 끊겼을 때 이어받기를 다시 시도하는 횟수·간격
const RESUME_TRIES = 3
const RESUME_WAIT_MS = 1500
// 답변 중·대기 중인 대화방이 있을 때 목록을 다시 읽는 간격
const LIST_POLL_MS = 3000

const EXAMPLES = [
  { icon: '💊', label: '부작용', q: '타이레놀 부작용 알려줘' },
  { icon: '📋', label: '내 약', q: '최근에 먹은 약 알려줘' },
  { icon: '🔀', label: '같이 먹기', q: '타이레놀이랑 내 약 같이 먹어도 돼?' },
  { icon: '📍', label: '약국·병원', q: '내 주변 약국이랑 병원 알려줘' },
]

// 처음 화면: 인사 + 질문 예시 + 사진으로 약 찾기 (약 봉투·처방전을 누르면 사진을 고르고 바로 약 이름을 찾는다, 알약은 준비 중)
function Welcome({ onPick, onPhoto }) {
  const fileRef = useRef(null)
  function pickPhoto(e) {
    const file = e.target.files?.[0]
    e.target.value = '' // 같은 사진을 다시 고를 수 있게
    if (file) onPhoto(file)
  }
  return (
    <div className="flex h-full flex-col items-center justify-center px-4 text-center">
      <div className="mb-3 flex h-14 w-14 items-center justify-center rounded-2xl bg-emerald-100 text-3xl">💊</div>
      <h2 className="text-lg font-semibold text-slate-800">무엇이 궁금하세요?</h2>
      <p className="mt-1 max-w-md text-sm text-slate-500">
        약 이름과 함께 물어보시면 등록된 약 정보 → 식약처 약 설명서 → 백과사전 순서로 찾아보고 답해 드려요.
      </p>
      <div className="mt-6 grid w-full max-w-xl grid-cols-1 gap-2 sm:grid-cols-2">
        {EXAMPLES.map((ex) => (
          <button
            key={ex.q}
            onClick={() => onPick(ex.q)}
            className="rounded-xl border border-slate-200 bg-white p-3 text-left text-sm shadow-sm transition hover:-translate-y-0.5 hover:border-emerald-300 hover:shadow"
          >
            <span className="text-lg">{ex.icon}</span>
            <span className="mt-1 block text-xs font-medium text-emerald-700">{ex.label}</span>
            <span className="block text-slate-600">{ex.q}</span>
          </button>
        ))}
      </div>
      {/* 사진 종류를 고른다: 약 봉투·처방전(지금 되는 것) / 알약(준비 중, 사용자 결정) */}
      <div className="mt-2 grid w-full max-w-xl grid-cols-2 gap-2">
        <input ref={fileRef} type="file" accept="image/*" onChange={pickPhoto} className="hidden" />
        <button
          onClick={() => fileRef.current?.click()}
          className="rounded-xl border border-slate-200 bg-white p-3 text-left text-sm shadow-sm transition hover:-translate-y-0.5 hover:border-emerald-300 hover:shadow"
        >
          <span className="text-lg">📄</span>
          <span className="mt-1 block text-xs font-medium text-emerald-700">약 봉투·처방전 사진</span>
          <span className="block text-slate-600">사진 속 약 이름으로 약 알아보기</span>
        </button>
        <button disabled className="cursor-not-allowed rounded-xl border border-dashed border-slate-200 bg-slate-50 p-3 text-left text-sm opacity-70">
          <span className="text-lg">💊</span>
          <span className="mt-1 block text-xs font-medium text-slate-500">
            알약 사진 <span className="ml-1 rounded bg-slate-200 px-1.5 py-0.5 text-[10px] font-normal">준비 중</span>
          </span>
          <span className="block text-slate-500">각인·모양·색으로 약 찾기</span>
        </button>
      </div>
    </div>
  )
}

// 이름 제안을 누르면: 질문 속 오타 단어를 제안한 이름으로 바꿔 다시 묻는다 (없으면 이름을 앞에 붙인다)
function withSuggestion(question, { original, name }) {
  return question.includes(original) ? question.replace(original, name) : `${name} ${question}`
}

// 사진에서 확인한 약 이름으로 만든 질문. 사진과 함께 쓴 글이 있으면 그 글을, 없으면 어떤 약인지 묻는다
function photoQuestion(names, text) {
  const list = names.join(', ')
  if (text) return `${list} ${text}`
  return names.length === 1 ? `${list} 어떤 약이야?` : `${list} 각각 어떤 약이야?`
}

// 최종 답(ChatResponse)의 근거·단계 등을 말풍선 모양으로 (서버 대화 기록의 extra도 같은 모양)
function responseFields(res) {
  return {
    steps: res?.steps ?? [],
    blocks: res?.blocks ?? [],
    sources: res?.sources,
    labelSources: res?.label_sources,
    webSources: res?.web_sources,
    recordSources: res?.record_sources,
    emergency: res?.emergency,
    suggestions: res?.suggestions,
    links: res?.links,
    placeMap: res?.place_map,
  }
}

// 대화 기록(DB)의 말 하나 → 말풍선
// 사진 카드: 대화 기록에 남긴 카드 내용 + 카드 메시지 번호 (질문함·추가함을 남길 때 씀)
function photoFromCard(card, messageId) {
  return { drugs: card.drugs ?? [], dispense_date: card.dispense_date ?? null, question: card.question ?? '', used: !!card.used, added: !!card.added, messageId }
}

// 사진 분석 중 안내 (방금 올렸을 때·다른 곳에 갔다 와서 다시 열었을 때 같은 문구)
const PHOTO_ANALYZING = '사진에서 약 이름을 찾는 중 (글자를 읽고 약 데이터를 찾는 데 1~3분쯤 걸려요)'
// 분석 중에 서버가 다시 켜져 카드를 채우지 못했을 때
const PHOTO_INTERRUPTED = '사진 분석이 중단됐어요. 사진을 다시 올려 주세요.'
// 다른 곳에 갔다 와서 분석 중인 카드를 다시 열면 이 간격으로 끝났는지 묻는다 (사진 분석은 중간 글자가 없어 WebSocket 대신)
const PHOTO_POLL_MS = 3000

function fromStored(m) {
  // 사진은 보기용으로 줄인 것을 서버에서 다시 받는다 (photoStored). 예전 대화·읽지 못한 사진은 '사진' 표시만
  // conversationId: 대화를 지울 때 그 대화의 사진을 메모리 캐시에서도 지우려고
  if (m.role === 'user') return { id: m.id, role: 'user', content: m.content, photoSent: !!m.extra?.photo, photoStored: !!m.extra?.photo_stored, conversationId: m.conversation_id }
  if (m.extra?.photo_card) {
    const card = m.extra.photo_card
    // 서버는 사진을 받자마자 '분석 중' 카드를 먼저 남기고, 끝나면 채운다 (실패·중단이면 안내 글)
    if (m.status === 'pending') return { id: m.id, role: 'assistant', content: '', steps: [], blocks: [], status: PHOTO_ANALYZING, pending: true, photoAnalyzing: true }
    if (m.status === 'error') return { id: m.id, role: 'assistant', content: card.failed || PHOTO_INTERRUPTED, failed: true }
    return { id: m.id, role: 'assistant', content: '', steps: [], blocks: [], photo: photoFromCard(card, m.id) }
  }
  // 만드는 중인 답도 모델을 읽는다 (안 읽으면 답하는 중에 다른 대화에 갔다 오면 모델 칸이 기본 모델로 바뀜)
  if (m.status === 'pending') return { id: m.id, role: 'assistant', content: '', steps: [], blocks: [], status: '이어서 받는 중', pending: true, model: m.extra?.model }
  return { id: m.id, role: 'assistant', content: m.content, failed: m.status === 'error', model: m.extra?.model, ...responseFields(m.extra) }
}

// 진행 상황 이벤트를 답변 자리(마지막 메시지)에 반영한다
// 아직 끝나지 않은 도구 호출(pending)은 실패로 확정한다 — error로 끊기면 tool_done이 오지 않기 때문
// 블록 조립: tool 호출과 답 토막이 온 순서대로 쌓는다 (서버 done의 blocks와 같은 순서, 위치·이름 매칭 없음).
// seq는 1, 2, 3... (서버가 chat_id와 함께 붙이는 번호와 같은 규칙, live는 끝난 뒤 서버 blocks로 바뀐다)
function pushBlock(blocks, block) {
  const next = [...blocks]
  const last = next[next.length - 1]
  if (block.kind === 'answer' && last?.kind === 'answer') next[next.length - 1] = { ...last, text: last.text + block.text }
  else if (block.kind === 'reasoning' && last?.kind === 'reasoning') {
    // 생각 조각은 이어 붙이고, 생각한 시간은 첫 조각부터 잰다 (끝나면 서버 blocks의 seconds로 바뀐다)
    next[next.length - 1] = { ...last, text: last.text + block.text, seconds: (Date.now() - last.startedAt) / 1000 }
  } else if (block.kind === 'reasoning') next.push({ ...block, seq: (last?.seq ?? 0) + 1, startedAt: Date.now(), seconds: 0 })
  else next.push({ ...block, seq: (last?.seq ?? 0) + 1 })
  return next
}

function failPendingBlocks(blocks) {
  return blocks.map((b) =>
    b.kind === 'tool' && b.step?.pending ? { ...b, step: { ...b.step, pending: false, found: false, failed: true } } : b,
  )
}

function applyEvent(msg, event) {
  // 계획 중인 AI의 생각: 받은 데까지의 전체 글이 오므로 그대로 바꿔 끼운다 (도구를 부르면 지움)
  if (event.type === 'thought') return { ...msg, liveThought: event.text }
  if (event.type === 'tool') {
    return { ...msg, blocks: pushBlock(msg.blocks, { kind: 'tool', step: { ...event.step, pending: true } }), status: event.message, liveThought: '' }
  }
  if (event.type === 'tool_done') {
    const step = { ...event.step, pending: false }
    const blocks = [...msg.blocks]
    const last = blocks[blocks.length - 1]
    if (last?.kind === 'tool') blocks[blocks.length - 1] = { ...last, step }
    else blocks.push({ kind: 'tool', step })
    return { ...msg, blocks, status: event.message }
  }
  // (죽은 코드) api/chat.js의 runSocket이 error 이벤트를 받으면 reject로 처리하므로 여기까지 오지 않는다.
  // 실제 오류 처리는 send()/follow()의 catch에서 failPendingBlocks로 한다 — 남아 있는 이유는 방어용
  if (event.type === 'error') return { ...msg, blocks: failPendingBlocks(msg.blocks), status: '도구 호출 실패', liveThought: '' }
  if (event.type === 'delta') return { ...msg, blocks: pushBlock(msg.blocks, { kind: 'answer', text: event.text }), content: msg.content + event.text }
  // 답을 쓰기 전 AI의 생각 (모델 원문). 화면은 'N초 동안 생각함'으로 접어 보여 준다
  if (event.type === 'reasoning') return { ...msg, blocks: pushBlock(msg.blocks, { kind: 'reasoning', text: event.text }) }
  // 답을 쓰는 단계(answering)에는 단계 번호 대신 '답변'을 보인다. 다시 생각하면(thinking) 단계로 돌아간다
  if (event.type === 'answering') return { ...msg, status: event.message, liveThought: '', answering: true }
  if (event.type === 'thinking') return { ...msg, status: event.message, liveThought: '', answering: false }
  return { ...msg, status: event.message, liveThought: '' }
}

export default function Chat() {
  const location = useLocation()
  const navigate = useNavigate()
  const [conversations, setConversations] = useState([])
  const [currentId, setCurrentId] = useState(() => Number(localStorage.getItem(CURRENT_KEY)) || null)
  const [messages, setMessages] = useState([])
  const [input, setInput] = useState('')
  const [image, setImage] = useState(null) // { file, preview }
  const [preparing, setPreparing] = useState(false) // 아이폰 사진(HEIC)을 JPG로 바꾸는 중
  const [listOpen, setListOpen] = useState(false) // 휴대폰에서 대화 목록 서랍을 열었는지
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState(null)
  // 사진 분석 전 건강정보 동의: 동의서(서버)와 동의를 기다리는 사진 { consent, text, picked, busy }
  const [consentAsk, setConsentAsk] = useState(null)
  const [models, setModels] = useState([])
  const [model, setModel] = useState(() => localStorage.getItem(MODEL_KEY))
  // 고를 수 있는 모델 목록·기본값 (모델을 다시 고를 때 쓴다)
  const modelsRef = useRef({ list: [], def: null })
  // 지금 대화에서 마지막으로 답한 모델. 새 대화면 null(브라우저에 기억한 값), 기록이 없는 예전 대화면 ''(기본 모델)
  const usedModelRef = useRef(null)
  const bottomRef = useRef(null)
  // 만드는 중인 답의 번호와 받은 진행 상황 개수 (끊기면 여기부터 이어받는다)
  const pendingRef = useRef({ messageId: null, seq: 0 })
  // 개발 모드(StrictMode)는 처음 효과를 두 번 돌린다 — 이어받기를 두 번 열면 문장이 두 번 붙는다
  const openedRef = useRef(false)
  // 지금 보고 있는 대화의 연결·불러오기. 다른 대화로 옮기면 abort해서 늦게 온 결과가 새 화면을 덮지 않게 한다
  // (답은 서버에서 계속 만들어지고, 그 대화로 돌아오면 다시 이어받는다)
  const viewRef = useRef(new AbortController())
  // 대화마다 쓰다 만 입력 (다른 대화로 옮겨도 글이 따라가지 않고, 돌아오면 다시 채운다). 새 대화는 'new'
  const draftsRef = useRef(new Map())
  // 채팅 화면이 떠 있는지 (다른 메뉴로 가면 사진 분석 확인을 멈춘다. StrictMode의 두 번 마운트에도 맞게 effect 안에서 켬)
  const aliveRef = useRef(true)
  useEffect(() => {
    aliveRef.current = true
    return () => {
      aliveRef.current = false
    }
  }, [])

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' })
  }, [messages])

  // 처음 열 때: 대화 목록, 보던 대화 (만드는 중인 답이 있으면 이어받기)
  useEffect(() => {
    if (openedRef.current) return
    openedRef.current = true
    refreshList()
    loadModels()
    // 홈 화면 입력창에서 넘어온 질문은 새 대화로 바로 묻는다 (새로고침에 다시 묻지 않게 state를 지움)
    const asked = location.state?.ask?.trim()
    if (asked) {
      navigate(location.pathname, { replace: true, state: null })
      rememberCurrent(null)
      send(asked, [], null)
      return
    }
    if (currentId) openConversation(currentId)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // 답변 중·대기 중인 대화방이 있으면 끝날 때까지 목록을 몇 초마다 다시 읽는다 (대기 → 답변 중 → 끝 표시가 바뀐다)
  const anyBusy = conversations.some((c) => c.answering || c.waiting)
  useEffect(() => {
    if (!anyBusy) return undefined
    const timer = setInterval(refreshList, LIST_POLL_MS)
    return () => clearInterval(timer)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [anyBusy])

  // 고를 수 있는 모델. 못 읽으면 고르기를 숨기고 서버 기본 모델로 답한다
  async function loadModels() {
    try {
      const data = await listChatModels()
      modelsRef.current = { list: data.models, def: data.default }
      setModels(data.models)
      applyModel()
    } catch {
      setModels([])
    }
  }

  // 대화마다 그 대화에서 쓴 모델을 고른다 (실측: 1번 대화에서 바꾼 모델이 2번 대화에도 그대로 남음).
  // 새 대화는 마지막으로 고른 모델, 쓸 수 없는 모델이면 서버 기본 모델
  function applyModel() {
    const { list, def } = modelsRef.current
    if (!list.length) return
    const want = usedModelRef.current ?? localStorage.getItem(MODEL_KEY)
    setModel(list.some((m) => m.id === want && m.available) ? want : def)
  }

  function chooseModel(id) {
    setModel(id)
    localStorage.setItem(MODEL_KEY, id)
  }

  const updateLast = (fn) => setMessages((prev) => [...prev.slice(0, -1), fn(prev[prev.length - 1])])

  function rememberCurrent(id) {
    setCurrentId(id)
    if (id) localStorage.setItem(CURRENT_KEY, String(id))
    else localStorage.removeItem(CURRENT_KEY)
  }

  function refreshList() {
    listConversations()
      .then((res) => setConversations(res.items))
      .catch(() => {}) // 목록을 못 불러와도 채팅은 된다
  }

  function onProgress(event) {
    if (typeof event.seq === 'number') pendingRef.current.seq = event.seq + 1
    updateLast((msg) => applyEvent(msg, event))
  }

  // 답이 끝났을 때: 최종 답(response) 또는 대화 기록에서 읽은 답(stored)으로 확정한다
  // 블록은 서버가 온 순서대로 쌓아 보내므로(live 조립과 같은 순서) 그대로 쓴다
  function settle(result) {
    if (result.stored) updateLast(() => fromStored(result.stored))
    else updateLast((msg) => ({ ...msg, pending: false, content: result.response.reply, ...responseFields(result.response), mapAutoStart: true }))
    pendingRef.current = { messageId: null, seq: 0 }
    refreshList()
  }

  // 만드는 중인 답을 이어받는다 (새로고침·연결 끊김 뒤). 서버는 그동안에도 답을 만들고 있었다
  async function follow(tries = RESUME_TRIES) {
    const { messageId, seq } = pendingRef.current
    const { signal } = viewRef.current
    setLoading(true)
    try {
      settle(await resumeChat(messageId, seq, onProgress, signal))
    } catch (err) {
      if (err.code === SOCKET_ABORTED || signal.aborted) return // 다른 대화로 옮김
      if (err.code === SOCKET_CLOSED && tries > 1) {
        await new Promise((r) => setTimeout(r, RESUME_WAIT_MS))
        if (signal.aborted) return
        return follow(tries - 1)
      }
      if (err.code === SOCKET_CLOSED) {
        // 서버에 닿지 못함 — 답은 서버에서 계속 만들어지고 있을 수 있어 실패로 적지 않는다.
        // 받은 글자가 하나도 없으면 빈 말풍선으로 두지 않고 끊김을 알린다
        updateLast((msg) => ({
          ...msg,
          pending: false,
          content: msg.content || '연결이 끊겼어요. 대화방을 다시 열면 완성된 답을 볼 수 있어요.',
        }))
        setError(err)
      } else {
        // 답을 만들다 실패(AI 서버 오류 등): 서버 대화 기록에도 실패로 남아 있다
        updateLast((msg) => ({ ...msg, blocks: failPendingBlocks(msg.blocks), pending: false, failed: true, content: err.message }))
      }
    } finally {
      if (!signal.aborted) setLoading(false)
    }
  }

  // 지금 대화에서 떠난다: 받던 연결만 닫는다 (서버는 답을 계속 만든다).
  // 쓰다 만 입력은 떠나는 대화에 맡기고 가려는 대화(nextId, 새 대화면 null)의 입력을 꺼낸다. 첨부 사진은 비운다
  function leave(nextId) {
    draftsRef.current.set(currentId ?? 'new', input)
    setInput(draftsRef.current.get(nextId ?? 'new') ?? '')
    attach(null)
    viewRef.current.abort()
    viewRef.current = new AbortController()
    pendingRef.current = { messageId: null, seq: 0 }
    setLoading(false)
    setError(null)
    refreshList() // 떠난 대화가 답변 중이면 목록에 표시
    return viewRef.current.signal
  }

  async function openConversation(id) {
    const signal = leave(id)
    try {
      const res = await getConversation(id)
      if (signal.aborted) return // 그사이 다른 대화를 눌렀다
      rememberCurrent(id)
      const loaded = res.messages.map(fromStored)
      setMessages(loaded)
      usedModelRef.current = [...loaded].reverse().find((m) => m.model)?.model ?? ''
      applyModel()
      const last = loaded[loaded.length - 1]
      if (last?.photoAnalyzing) {
        // 사진을 분석하는 중 (다른 곳에 갔다 옴): 끝날 때까지 몇 초마다 다시 받아 카드로 바꾼다. 그동안 이 방은 입력을 막음
        setLoading(true)
        waitPhoto(id, last.id, signal)
      } else if (last?.pending) {
        // 처음(0)부터 다시 받아 생각 과정·문장을 다시 그린다
        pendingRef.current = { messageId: last.id, seq: 0 }
        follow()
      }
    } catch (err) {
      if (signal.aborted) return
      if (err.status === 404) newChat() // 지운 대화거나 다른 계정의 대화
      else setError(err)
    }
  }

  // 사진 분석이 끝날 때까지 PHOTO_POLL_MS마다 대화 내용을 다시 받는다. 다른 대화로 가거나 화면을 떠나면(signal) 멈춘다
  async function waitPhoto(id, messageId, signal) {
    while (!signal.aborted && aliveRef.current) {
      await new Promise((resolve) => setTimeout(resolve, PHOTO_POLL_MS))
      if (signal.aborted || !aliveRef.current) return
      let res
      try {
        res = await getConversation(id)
      } catch {
        continue // 잠깐 끊겼으면 다음에 다시
      }
      if (signal.aborted) return
      const loaded = res.messages.map(fromStored)
      if (loaded.some((m) => m.id === messageId && m.photoAnalyzing)) continue
      setMessages(loaded)
      setLoading(false)
      refreshList()
      return
    }
  }

  async function send(text, drugNames = [], conversationId = currentId) {
    const question = text.trim()
    if (!question || loading) return
    // 대화 기록은 보내지 않는다 — 서버가 대화방(DB)에서 읽는다. 답변 자리를 먼저 만들고 진행 상황이 올 때마다 채운다
    setMessages((prev) => [
      ...prev,
      { role: 'user', content: question },
      { role: 'assistant', content: '', steps: [], blocks: [], status: '보내는 중', pending: true, animate: true },
    ])
    setInput('')
    draftsRef.current.delete(conversationId ?? 'new') // 보낸 글은 다시 채우지 않는다
    setError(null)
    setLoading(true)
    pendingRef.current = { messageId: null, seq: 0 }
    const { signal } = viewRef.current
    try {
      const result = await askChat({ conversationId: conversationId, content: question, drugNames, model }, (started) => {
        pendingRef.current.messageId = started.message_id
        usedModelRef.current = model // 이 대화는 이제 이 모델로 답함
        updateLast((msg) => ({ ...msg, id: started.message_id }))
        if (started.conversation_id !== conversationId) rememberCurrent(started.conversation_id)
        refreshList() // 새 대화방이 생기거나, 이 대화가 '답변 중·대기 중'으로 바뀐다
      }, onProgress, signal)
      settle(result)
    } catch (err) {
      if (err.code === SOCKET_ABORTED || signal.aborted) return // 다른 대화로 옮김 — 답은 서버에서 계속 만든다
      if (pendingRef.current.messageId && err.code === SOCKET_CLOSED) {
        // 질문은 저장됐고 서버가 답을 만드는 중 — 받은 곳부터 이어받는다 (끝날 때까지 기다려야 입력창이 일찍 풀리지 않는다)
        return await follow()
      }
      if (pendingRef.current.messageId) {
        // 답을 만들다 실패: 서버 대화 기록에도 실패로 남는다
        updateLast((msg) => ({ ...msg, blocks: failPendingBlocks(msg.blocks), pending: false, failed: true, content: err.message }))
      } else {
        setMessages((prev) => prev.slice(0, -2)) // 질문이 저장되지 않았으면 방금 넣은 두 말풍선을 지운다
        setInput(question)
        setError(err)
      }
    } finally {
      if (!signal.aborted) setLoading(false)
    }
  }

  function newChat() {
    leave(null)
    messages.forEach((m) => m.image && URL.revokeObjectURL(m.image))
    rememberCurrent(null)
    setMessages([])
    setError(null)
    usedModelRef.current = null
    applyModel()
  }

  // 제목 바꾸기: 목록에 먼저 보이고, 실패하면 서버 목록으로 되돌린다
  async function changeTitle(id, title) {
    setConversations((prev) => prev.map((c) => (c.id === id ? { ...c, title } : c)))
    try {
      await renameConversation(id, title)
    } catch (err) {
      setError(err)
      refreshList()
    }
  }

  async function removeConversation(id) {
    if (!window.confirm('이 대화를 지울까요? 지운 대화는 되돌릴 수 없어요.')) return
    try {
      await deleteConversation(id)
      forgetChatPhotos(id) // 그 대화의 사진도 메모리 캐시에서 지운다
      if (id === currentId) newChat()
      refreshList()
    } catch (err) {
      setError(err)
    }
  }

  // 아이폰 사진(HEIC)이면 JPG로 바꾼다 (사용자 결정 A, Chrome은 HEIC를 띄우지 못함). 못 바꾸면 null
  async function prepare(file) {
    if (!file) return null
    setPreparing(true)
    try {
      return await toJpegIfHeic(file)
    } catch {
      setError(new Error('사진을 열지 못했어요. JPG나 PNG 사진으로 다시 골라 주세요.'))
      return null
    } finally {
      setPreparing(false)
    }
  }

  async function attach(picked) {
    const file = await prepare(picked)
    if (picked && !file) return
    if (image) URL.revokeObjectURL(image.preview)
    setImage(file ? { file, preview: URL.createObjectURL(file) } : null)
  }

  // 사진을 보내면: 서버가 약 이름을 찾아 확인 → 화면에 확인 카드. 답변은 사용자가 이름을 고른 뒤 글자 질문으로 한다
  // picked: 처음 화면의 사진 카드처럼 입력창을 거치지 않고 바로 보낼 사진
  // 동의 전에는 사진을 읽지 않는다: 지금 버전에 동의하지 않았으면 동의서 창을 먼저 띄운다 (서버도 403으로 막음)
  async function sendPhoto(text, picked = image) {
    if (!picked || loading) return
    setError(null)
    try {
      const consent = await getConsent(HEALTH_INFO_CONSENT)
      if (!consent.agreed) {
        setConsentAsk({ consent, text, picked, busy: false })
        return
      }
    } catch (err) {
      setError(err)
      return
    }
    await runPhoto(text, picked)
  }

  async function agreePhotoConsent() {
    const { consent, text, picked } = consentAsk
    setConsentAsk((ask) => ({ ...ask, busy: true }))
    try {
      await agreeConsent(HEALTH_INFO_CONSENT, consent.version)
    } catch (err) {
      setConsentAsk(null)
      setError(err)
      return
    }
    setConsentAsk(null)
    await runPhoto(text, picked)
  }

  function declinePhotoConsent() {
    setConsentAsk(null)
    setError(new Error('민감정보(건강정보) 수집·이용에 동의해야 사진을 분석할 수 있어요.'))
  }

  async function runPhoto(text, picked) {
    const { file, preview } = picked
    setMessages((prev) => [
      ...prev,
      { role: 'user', content: text.trim(), image: preview, local: true },
      { role: 'assistant', content: '', steps: [], status: PHOTO_ANALYZING, pending: true, local: true },
    ])
    setInput('')
    if (picked === image) setImage(null) // 미리보기 주소는 말풍선이 계속 쓰므로 여기서 지우지 않는다
    setError(null)
    setLoading(true)
    const { signal } = viewRef.current
    try {
      const res = await findPhotoDrugs(await fitUploadLimit(file), { question: text.trim(), conversationId: currentId })
      refreshList() // 카드는 대화 기록에 남았다 (대화방이 없었으면 새로 생김)
      if (signal.aborted) return
      if (res.conversation_id && res.conversation_id !== currentId) rememberCurrent(res.conversation_id)
      updateLast((msg) => ({
        ...msg,
        id: res.message_id,
        pending: false,
        photo: { drugs: res.drugs, dispense_date: res.dispense_date ?? null, question: text.trim(), used: false, added: false, messageId: res.message_id },
      }))
    } catch (err) {
      refreshList() // 실패 카드도 대화 기록에 남았다 (사진을 받은 뒤 실패했으면)
      if (signal.aborted) return
      setMessages((prev) => prev.slice(0, -1))
      setError(err)
      // 그사이 동의서가 바뀌었으면(서버 403) 새 동의서를 보여 준다
      if (err.code === 'CONSENT_REQUIRED') getConsent(HEALTH_INFO_CONSENT).then((consent) => setConsentAsk({ consent, text, picked, busy: false })).catch(() => {})
    } finally {
      if (!signal.aborted) setLoading(false)
    }
  }

  // 카드에서 한 일을 대화 기록에도 남긴다 (다시 열어도 같은 버튼 상태). 못 남겨도 화면은 그대로
  function markPhoto(photo, mark) {
    if (photo?.messageId) markPhotoCard(photo.messageId, mark).catch(() => {})
  }

  function addedPhoto(index) {
    setMessages((prev) => prev.map((m, i) => (i === index ? { ...m, photo: { ...m.photo, added: true } } : m)))
    markPhoto(messages[index].photo, { added: true })
  }

  function askPhoto(index, names) {
    const question = photoQuestion(names, messages[index].photo.question)
    setMessages((prev) => prev.map((m, i) => (i === index ? { ...m, photo: { ...m.photo, used: true } } : m)))
    markPhoto(messages[index].photo, { used: true })
    send(question, names)
  }

  return (
    <div className="flex h-full overflow-hidden bg-page">
      <ConversationList
        items={conversations}
        currentId={currentId}
        busyId={loading ? currentId : null}
        onSelect={(id) => {
          setListOpen(false)
          if (id !== currentId) openConversation(id)
        }}
        onNew={() => {
          setListOpen(false)
          newChat()
        }}
        onDelete={removeConversation}
        onRename={changeTitle}
        open={listOpen}
        onClose={() => setListOpen(false)}
      />
      <div className="flex min-w-0 flex-1 flex-col">
      <div className="flex items-center gap-2 px-3 py-3 sm:px-5">
        {/* 휴대폰: 예시처럼 '☰ 대화 제목' 알약 버튼으로 대화 목록을 연다 */}
        <button
          type="button"
          onClick={() => setListOpen(true)}
          aria-label="대화 목록 열기"
          className="flex min-w-0 max-w-[60%] items-center gap-2 rounded-full bg-bubble px-4 py-2.5 text-[15px] font-medium text-slate-900 sm:hidden"
        >
          <Icon name="menu" className="h-5 w-5 shrink-0 text-slate-600" />
          <span className="truncate">{conversations.find((c) => c.id === currentId)?.title || '새 대화'}</span>
        </button>
        <div className="hidden min-w-0 flex-1 sm:block">
          <h1 className="truncate text-[15px] font-semibold text-slate-900">
            {conversations.find((c) => c.id === currentId)?.title || 'U-Fill 복약 도우미'}
          </h1>
          <p className="truncate text-xs text-slate-500">찾은 자료로만 답해요 · 대화는 내 계정에 저장돼요</p>
        </div>
        <div className="flex-1 sm:hidden" />
        {/* 휴대폰 채팅은 위 제목 줄이 없어 여기서 밝게·어둡게 (넓은 화면은 왼쪽 아이콘 줄) */}
        <ThemeToggle className="flex h-10 w-10 shrink-0 items-center justify-center rounded-full text-slate-500 hover:bg-bubble md:hidden" />
        <ModelPicker models={models} value={model} onChange={chooseModel} disabled={loading} />
        {messages.length > 0 && (
          <button
            type="button"
            onClick={newChat}
            className="hidden rounded-full bg-bubble px-4 py-2 text-xs text-slate-700 hover:bg-slate-200 sm:block"
          >
            새 대화
          </button>
        )}
      </div>

      <div className="flex-1 overflow-y-auto px-3 py-4 sm:px-6">
        {messages.length === 0 ? (
          <Welcome onPick={send} onPhoto={async (picked) => { const file = await prepare(picked); if (file) sendPhoto('', { file, preview: URL.createObjectURL(file) }) }} />
        ) : (
          <div className="mx-auto max-w-4xl space-y-5">
            {messages.map((m, i) => (
              <MessageBubble
                key={i}
                message={m}
                onSuggest={loading ? null : (sg) => send(withSuggestion(messages[i - 1]?.content ?? '', sg))}
                onAskPhoto={loading ? null : (names) => askPhoto(i, names)}
                onAddedPhoto={() => addedPhoto(i)}
              />
            ))}
            <div ref={bottomRef} />
          </div>
        )}
      </div>

      <div className="px-3 pt-2 pb-3 sm:px-6">
        <div className="mx-auto max-w-4xl space-y-2">
          <ErrorMessage error={error} />
          {preparing && <p className="text-center text-xs text-slate-500">사진 준비 중… (아이폰 사진을 JPG로 바꾸고 있어요)</p>}
          <ChatComposer
            value={input}
            onChange={setInput}
            onSend={() => (image ? sendPhoto(input) : send(input))}
            disabled={loading}
            image={image}
            onImage={attach}
          />
          <p className="text-center text-[11px] text-slate-500">AI 답변은 틀릴 수 있어요. 복용 전 의사·약사와 꼭 상담하세요.</p>
          {consentAsk && (
            <ConsentDialog consent={consentAsk.consent} busy={consentAsk.busy} onAgree={agreePhotoConsent} onDecline={declinePhotoConsent} />
          )}
        </div>
      </div>
      </div>
    </div>
  )
}
