import { useEffect, useRef, useState } from 'react'
import { findPhotoDrugs, streamChat } from '../api'
import ChatComposer from '../components/chat/ChatComposer.jsx'
import MessageBubble from '../components/chat/MessageBubble.jsx'
import { ErrorMessage } from '../components/common/Status.jsx'
import { shrinkImage } from '../utils/image.js'

// 서버에 보낼 지난 대화 수 (백엔드 최대 20개)
const MAX_HISTORY = 20

const EXAMPLES = [
  { icon: '💊', label: '부작용', q: '타이레놀 부작용 알려줘' },
  { icon: '⚠️', label: '주의사항', q: '와파린 먹을 때 조심할 거 있어?' },
  { icon: '📋', label: '내 약', q: '내가 먹고 있는 약 알려줘' },
  { icon: '🔀', label: '같이 먹기', q: '소염진통정이랑 내 약 같이 먹어도 돼?' },
  { icon: '🥗', label: '음식', q: '항응고정 먹을 때 피해야 할 음식 있어?' },
  { icon: '🍺', label: '술', q: '판콜에이 먹고 술 마셔도 돼?' },
]

// 처음 화면: 인사 + 질문 예시
function Welcome({ onPick }) {
  return (
    <div className="flex h-full flex-col items-center justify-center px-4 text-center">
      <div className="mb-3 flex h-14 w-14 items-center justify-center rounded-2xl bg-emerald-100 text-3xl">💊</div>
      <h2 className="text-lg font-semibold text-slate-800">무엇이 궁금하세요?</h2>
      <p className="mt-1 max-w-md text-sm text-slate-500">
        약 이름과 함께 물어보시면 등록된 약 정보 → 식약처 약 설명서 → 백과사전 순서로 찾아보고 답해 드려요.
      </p>
      <div className="mt-6 grid w-full max-w-xl grid-cols-2 gap-2 sm:grid-cols-3">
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

// 진행 상황 이벤트를 답변 자리(마지막 메시지)에 반영한다
function applyEvent(msg, event) {
  if (event.type === 'tool') return { ...msg, steps: [...msg.steps, { ...event.step, pending: true }], status: event.message }
  if (event.type === 'tool_done') {
    const steps = [...msg.steps]
    steps[steps.length - 1] = { ...event.step, pending: false }
    return { ...msg, steps, status: event.message }
  }
  if (event.type === 'delta') return { ...msg, content: msg.content + event.text }
  return { ...msg, status: event.message }
}

export default function Chat() {
  const [messages, setMessages] = useState([])
  const [input, setInput] = useState('')
  const [image, setImage] = useState(null) // { file, preview }
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState(null)
  const bottomRef = useRef(null)

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' })
  }, [messages])

  const updateLast = (fn) => setMessages((prev) => [...prev.slice(0, -1), fn(prev[prev.length - 1])])

  async function send(text, drugNames = []) {
    const question = text.trim()
    if (!question || loading) return
    // 서버에는 끝난 대화의 role·content만 보낸다 (사진 확인 카드처럼 이 화면에만 있는 메시지는 빼고)
    const history = [...messages.filter((m) => !m.local), { role: 'user', content: question }]
      .slice(-MAX_HISTORY)
      .map(({ role, content }) => ({ role, content }))
    // 답변 자리를 먼저 만들고, 진행 상황·문장이 올 때마다 채운다
    setMessages((prev) => [
      ...prev,
      { role: 'user', content: question },
      { role: 'assistant', content: '', steps: [], status: '보내는 중', pending: true, animate: true },
    ])
    setInput('')
    setError(null)
    setLoading(true)
    try {
      const res = await streamChat(history, (event) => updateLast((msg) => applyEvent(msg, event)), drugNames)
      // 최종 답변으로 확정한다 (규칙이 붙인 안내 문장, 숫자 검사 결과 포함)
      updateLast((msg) => ({
        ...msg,
        pending: false,
        content: res.reply,
        steps: res.steps,
        sources: res.sources,
        labelSources: res.label_sources,
        webSources: res.web_sources,
        emergency: res.emergency,
        suggestions: res.suggestions,
      }))
    } catch (err) {
      setMessages((prev) => prev.slice(0, -1)) // 채우던 답변 자리는 지운다
      setError(err)
    } finally {
      setLoading(false)
    }
  }

  function attach(file) {
    if (image) URL.revokeObjectURL(image.preview)
    setImage(file ? { file, preview: URL.createObjectURL(file) } : null)
  }

  // 사진을 보내면: 서버가 약 이름을 찾아 확인 → 화면에 확인 카드. 답변은 사용자가 이름을 고른 뒤 글자 질문으로 한다
  async function sendPhoto(text) {
    if (!image || loading) return
    const { file, preview } = image
    setMessages((prev) => [
      ...prev,
      { role: 'user', content: text.trim(), image: preview, local: true },
      { role: 'assistant', content: '', steps: [], status: '사진에서 약 이름을 찾는 중', pending: true, local: true },
    ])
    setInput('')
    setImage(null) // 미리보기 주소는 말풍선이 계속 쓰므로 여기서 지우지 않는다
    setError(null)
    setLoading(true)
    try {
      const res = await findPhotoDrugs(await shrinkImage(file))
      updateLast((msg) => ({ ...msg, pending: false, photo: { drugs: res.drugs, question: text.trim(), used: false } }))
    } catch (err) {
      setMessages((prev) => prev.slice(0, -1))
      setError(err)
    } finally {
      setLoading(false)
    }
  }

  function askPhoto(index, names) {
    const question = photoQuestion(names, messages[index].photo.question)
    setMessages((prev) => prev.map((m, i) => (i === index ? { ...m, photo: { ...m.photo, used: true } } : m)))
    send(question, names)
  }

  function clearChat() {
    messages.forEach((m) => m.image && URL.revokeObjectURL(m.image))
    setMessages([])
    setError(null)
  }

  return (
    <div className="flex h-[calc(100vh-11rem)] flex-col overflow-hidden rounded-2xl border border-slate-200 bg-slate-50 shadow-sm">
      <div className="flex items-center gap-3 border-b border-slate-200 bg-white px-4 py-3">
        <div className="flex h-9 w-9 items-center justify-center rounded-full bg-emerald-100 text-lg">💊</div>
        <div className="min-w-0 flex-1">
          <h1 className="text-sm font-semibold text-slate-900">
            U-Fill 복약 도우미 <span className="ml-1 text-xs font-normal text-slate-400">F07</span>
          </h1>
          <p className="truncate text-xs text-slate-500">찾은 자료로만 답해요 · 대화 내용은 저장하지 않아요</p>
        </div>
        {messages.length > 0 && (
          <button
            type="button"
            disabled={loading}
            onClick={clearChat}
            className="rounded-full border border-slate-200 px-3 py-1 text-xs text-slate-600 hover:bg-slate-50 disabled:opacity-50"
          >
            새 대화
          </button>
        )}
      </div>

      <div className="flex-1 overflow-y-auto px-4 py-5">
        {messages.length === 0 ? (
          <Welcome onPick={send} />
        ) : (
          <div className="mx-auto max-w-3xl space-y-4">
            {messages.map((m, i) => (
              <MessageBubble
                key={i}
                message={m}
                onSuggest={loading ? null : (sg) => send(withSuggestion(messages[i - 1]?.content ?? '', sg))}
                onAskPhoto={loading ? null : (names) => askPhoto(i, names)}
              />
            ))}
            <div ref={bottomRef} />
          </div>
        )}
      </div>

      <div className="border-t border-slate-200 bg-white px-4 py-3">
        <div className="mx-auto max-w-3xl space-y-2">
          <ErrorMessage error={error} />
          <ChatComposer
            value={input}
            onChange={setInput}
            onSend={() => (image ? sendPhoto(input) : send(input))}
            disabled={loading}
            image={image}
            onImage={attach}
          />
          <p className="text-center text-[11px] text-slate-400">AI 답변은 틀릴 수 있어요. 복용 전 의사·약사와 꼭 상담하세요.</p>
        </div>
      </div>
    </div>
  )
}
