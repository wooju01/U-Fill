import { useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import Icon from '../components/common/Icon.jsx'
import { NAV_ITEMS, ROUTES } from '../constants/routes.js'
import { useApi } from '../hooks/useApi.js'
import { getHealth } from '../api'

// 홈: 가운데 큰 입력창(치면 AI 채팅 새 대화로 바로 묻기) + 예시 질문 + 기능 카드
const MENUS = NAV_ITEMS.filter((item) => item.desc)
const EXAMPLES = ['타이레놀 부작용 알려줘', '속이 쓰린데 무슨 약이 있어?', '와파린이랑 아스피린 같이 먹어도 돼?']

export default function Home() {
  const health = useApi(getHealth)
  const navigate = useNavigate()
  const [text, setText] = useState('')

  function ask(question) {
    const q = question.trim()
    if (q) navigate(ROUTES.chat, { state: { ask: q } })
  }

  const down = health.error || (health.data && (health.data.api !== 'up' || health.data.db !== 'up'))

  return (
    <div className="mx-auto flex max-w-3xl flex-col items-center pt-6 sm:pt-14">
      <div className="mb-4 flex h-14 w-14 items-center justify-center rounded-3xl bg-emerald-600 text-2xl font-bold text-white shadow-sm">U</div>
      <h1 className="text-center text-2xl font-semibold tracking-tight text-slate-900 sm:text-3xl">무엇이 궁금하세요?</h1>
      <p className="mt-2 text-center text-sm text-slate-500">약 이름, 증상, 같이 먹는 약 무엇이든 물어보세요.</p>

      <form
        onSubmit={(e) => {
          e.preventDefault()
          ask(text)
        }}
        className="mt-7 flex w-full items-center gap-2 rounded-[28px] bg-bubble py-2 pl-5 pr-2 ring-1 ring-slate-200 focus-within:ring-slate-300"
      >
        <input
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder="예: 감기약 먹고 운전해도 돼?"
          className="min-w-0 flex-1 bg-transparent py-2 text-[15px] text-slate-800 outline-none placeholder:text-slate-400"
          aria-label="AI에게 물어보기"
        />
        <button
          type="submit"
          disabled={!text.trim()}
          className="flex h-10 w-10 shrink-0 items-center justify-center rounded-full bg-slate-800 text-panel transition-colors hover:bg-slate-900 disabled:bg-transparent disabled:text-slate-400"
          aria-label="물어보기"
        >
          <Icon name="send" />
        </button>
      </form>

      <div className="mt-3 flex flex-wrap justify-center gap-2">
        {EXAMPLES.map((q) => (
          <button
            key={q}
            type="button"
            onClick={() => ask(q)}
            className="rounded-full border border-slate-200 px-3.5 py-1.5 text-[13px] text-slate-600 transition-colors hover:bg-bubble hover:text-slate-800"
          >
            {q}
          </button>
        ))}
      </div>

      <section className="mt-12 grid w-full grid-cols-2 gap-3 sm:grid-cols-3">
        {MENUS.map((m) => (
          <Link
            key={m.to}
            to={m.to}
            className="group flex flex-col gap-3 rounded-3xl bg-panel p-4 ring-1 ring-slate-200 transition hover:-translate-y-0.5 hover:ring-slate-300 sm:p-5"
          >
            <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-bubble text-slate-700 transition-colors group-hover:bg-emerald-50 group-hover:text-emerald-700">
              <Icon name={m.icon} />
            </span>
            <span>
              <span className="block text-[15px] font-semibold text-slate-900">{m.label}</span>
              <span className="mt-0.5 block text-[13px] leading-5 text-slate-500">{m.desc}</span>
            </span>
          </Link>
        ))}
      </section>

      <p className="mt-10 flex items-center gap-1.5 text-xs text-slate-400">
        <span className={`h-1.5 w-1.5 rounded-full ${down ? 'bg-red-500' : health.data ? 'bg-emerald-500' : 'bg-slate-300'}`} />
        {health.error ? '서버 연결 실패' : `API ${health.data?.api ?? '?'} · DB ${health.data?.db ?? '?'}`}
        {health.data?.mock_parts?.length > 0 && ` · mock: ${health.data.mock_parts.join(', ')}`}
      </p>
    </div>
  )
}
