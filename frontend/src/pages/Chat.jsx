import { useEffect, useRef, useState } from 'react'
import { Link } from 'react-router-dom'
import { streamChat } from '../api'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import WarningBadge from '../components/common/WarningBadge.jsx'
import { ROUTES } from '../constants/routes.js'
import { buttonClass, inputClass } from '../styles/classes.js'

// 서버에 보낼 지난 대화 수 (백엔드 최대 20개)
const MAX_HISTORY = 20

const EXAMPLES = ['타이레놀 부작용 알려줘', '와파린 먹을 때 조심할 거 있어?', '내가 먹고 있는 약 알려줘', '소염진통정이랑 내 약 같이 먹어도 돼?', '항응고정 먹을 때 피해야 할 음식 있어?']

// 말풍선 하나. AI 답변에는 근거 약 정보 링크를 붙인다.
function Bubble({ message }) {
  const isUser = message.role === 'user'
  return (
    <div className={`flex ${isUser ? 'justify-end' : 'justify-start'}`}>
      <div
        className={`max-w-[85%] rounded-2xl px-4 py-3 text-sm leading-6 ${
          isUser ? 'bg-emerald-600 text-white' : message.emergency ? 'border border-red-300 bg-red-50 text-red-900' : 'bg-white text-slate-800 shadow-sm'
        }`}
      >
        {message.emergency && <WarningBadge level="danger">응급 안내</WarningBadge>}
        {message.steps?.length > 0 && (
          <details className="mb-1 text-xs text-slate-400">
            <summary className="cursor-pointer">사용한 도구: {message.steps.map((st) => st.tool).join(' → ')}</summary>
            <ol className="mt-1 list-decimal space-y-0.5 pl-4">
              {message.steps.map((st, i) => (
                <li key={i}>
                  {st.thought && <span>{st.thought} → </span>}
                  <span className="text-slate-500">{st.tool}{st.query && ` (${st.query.slice(0, 20)})`}</span>{' '}
                  <span>{st.found ? '찾음' : '결과 없음'}</span>
                </li>
              ))}
            </ol>
          </details>
        )}
        <p className="whitespace-pre-wrap">{message.content}</p>
        {message.sources?.length > 0 && (
          <div className="mt-2 border-t border-slate-100 pt-2 text-xs text-slate-500">
            <p className="mb-1">근거</p>
            <ul className="space-y-0.5">
              {message.sources.map((s, i) => (
                <li key={i}>
                  <Link to={ROUTES.drugDetail(s.kind, s.drug_id)} className="hover:underline">
                    {s.product_name} · {s.section_type}
                  </Link>{' '}
                  <span className="text-slate-400">({s.source})</span>
                </li>
              ))}
            </ul>
          </div>
        )}
        {message.labelSources?.length > 0 && (
          <div className="mt-2 border-t border-slate-100 pt-2 text-xs text-slate-500">
            <p className="mb-1">근거 (식약처 공식 자료)</p>
            <ul className="space-y-0.5">
              {message.labelSources.map((s, i) => (
                <li key={i}>
                  <a href={s.url} target="_blank" rel="noopener noreferrer" className="hover:underline">
                    {s.product_name} · {s.section_type}
                  </a>{' '}
                  <span className="text-slate-400">({s.source})</span>
                </li>
              ))}
            </ul>
          </div>
        )}
        {message.webSources?.length > 0 && (
          <div className="mt-2 border-t border-slate-100 pt-2 text-xs text-slate-500">
            <p className="mb-1">
              <WarningBadge level="warning">확인되지 않은 정보 (백과사전)</WarningBadge>
            </p>
            <p className="mb-1">우리 약 정보와 식약처 자료에 없어 백과사전 내용으로 답했어요. 복약 기준으로 확인된 정보가 아니니 아래 링크를 직접 확인하세요.</p>
            <ul className="space-y-0.5">
              {message.webSources.map((w, i) => (
                <li key={i}>
                  <a href={w.url} target="_blank" rel="noopener noreferrer" className="hover:underline">
                    {w.title}
                  </a>
                </li>
              ))}
            </ul>
          </div>
        )}
      </div>
    </div>
  )
}

// 답변을 만드는 동안 에이전트가 지금 무엇을 하는지 보여 준다 (서버가 보내는 진행 상황을 그대로 표시)
function LiveProgress({ live }) {
  return (
    <div className="flex justify-start">
      <div className="max-w-[85%] rounded-2xl bg-white px-4 py-3 text-xs text-slate-500 shadow-sm">
        <ol className="space-y-1">
          {live.steps.map((st, i) => (
            <li key={i}>
              <span className={st.pending ? 'text-emerald-700' : ''}>
                {st.pending ? '⏳' : st.found ? '✓' : '·'} {st.tool}
                {st.query && <span className="text-slate-400"> ({st.query.slice(0, 20)})</span>}
                {!st.pending && <span className="text-slate-400"> — {st.found ? '찾음' : '결과 없음'}</span>}
              </span>
              {st.thought && <p className="pl-4 text-slate-400">{st.thought}</p>}
            </li>
          ))}
        </ol>
        <p className={`${live.steps.length ? 'mt-2' : ''} animate-pulse text-slate-600`}>{live.status}…</p>
      </div>
    </div>
  )
}

export default function Chat() {
  const [messages, setMessages] = useState([])
  const [input, setInput] = useState('')
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState(null)
  // 진행 상황: 단계 목록 + 지금 하는 일
  const [live, setLive] = useState(null)
  const bottomRef = useRef(null)

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: 'smooth' })
  }, [messages, loading, live])

  async function send(text) {
    const question = text.trim()
    if (!question || loading) return
    const next = [...messages, { role: 'user', content: question }]
    setMessages(next)
    setInput('')
    setError(null)
    setLoading(true)
    try {
      // 서버에는 role·content만 보낸다
      const history = next.slice(-MAX_HISTORY).map(({ role, content }) => ({ role, content }))
      setLive({ steps: [], status: '보내는 중' })
      const res = await streamChat(history, (event) => {
        setLive((prev) => {
          if (event.type === 'tool') return { steps: [...prev.steps, { ...event.step, pending: true }], status: event.message }
          if (event.type === 'tool_done') {
            const steps = [...prev.steps]
            steps[steps.length - 1] = { ...event.step, pending: false }
            return { steps, status: event.message }
          }
          return { ...prev, status: event.message }
        })
      })
      setMessages([...next, { role: 'assistant', content: res.reply, sources: res.sources, labelSources: res.label_sources, webSources: res.web_sources, steps: res.steps, emergency: res.emergency }])
    } catch (err) {
      setError(err)
    } finally {
      setLive(null)
      setLoading(false)
    }
  }

  return (
    <div className="flex h-[calc(100vh-12rem)] flex-col">
      <PageTitle feature="F07">AI 채팅</PageTitle>
      <p className="mb-3 text-xs text-slate-500">
        AI가 질문을 보고 생각한 뒤 도구(약 정보 검색·식약처 약 설명서·내 약·같이 먹어도 되는지·음식 주의)를 차례로 불러, 그 결과로 답합니다. 우리 약 정보에 없으면 식약처 약 설명서(e약은요·허가정보)에서, 거기도 없으면 백과사전에서 찾습니다(확인되지 않은 정보로 표시). 대화 내용은 서버에 저장하지 않습니다.
      </p>

      <div className="flex-1 space-y-3 overflow-y-auto rounded-lg bg-slate-100 p-4">
        {messages.length === 0 && (
          <div className="space-y-2 text-sm text-slate-500">
            <p>약에 대해 궁금한 점을 물어보세요. 예:</p>
            {EXAMPLES.map((q) => (
              <button key={q} onClick={() => send(q)} className="block rounded-full bg-white px-3 py-1 text-left text-emerald-700 hover:bg-emerald-50">
                {q}
              </button>
            ))}
          </div>
        )}
        {messages.map((m, i) => <Bubble key={i} message={m} />)}
        {loading && live && <LiveProgress live={live} />}
        <div ref={bottomRef} />
      </div>

      <ErrorMessage error={error} />

      <form onSubmit={(e) => { e.preventDefault(); send(input) }} className="mt-3 flex gap-2">
        <input
          className={`${inputClass} flex-1`}
          value={input}
          maxLength={2000}
          onChange={(e) => setInput(e.target.value)}
          placeholder="예: 와파린이랑 같이 먹으면 안 되는 약 있어?"
          disabled={loading}
        />
        <button className={buttonClass} disabled={loading || !input.trim()}>보내기</button>
        {messages.length > 0 && (
          <button type="button" onClick={() => { setMessages([]); setError(null) }} className="text-sm text-slate-500 hover:text-slate-700">
            새 대화
          </button>
        )}
      </form>
    </div>
  )
}
