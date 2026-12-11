import { Link } from 'react-router-dom'
import { NAV_ITEMS } from '../constants/routes.js'
import { useApi } from '../hooks/useApi.js'
import { ErrorMessage, Loading } from '../components/common/Status.jsx'
import { getHealth, getSummary } from '../api'

// 홈 카드 메뉴 = 상단 메뉴 중 설명이 있는 항목
const MENUS = NAV_ITEMS.filter((item) => item.desc)

export default function Home() {
  const summary = useApi(getSummary)
  const health = useApi(getHealth)

  return (
    <div className="space-y-6">
      {/* F12 복용 상태 요약 카드 */}
      <section className="rounded-xl border border-emerald-200 bg-emerald-50 p-5">
        <h2 className="mb-2 font-semibold text-emerald-900">오늘의 복용 요약 <span className="text-xs font-normal">F12</span></h2>
        {summary.loading && <Loading />}
        <ErrorMessage error={summary.error} />
        {summary.data && (
          <ul className="space-y-1 text-sm text-emerald-900">
            {summary.data.lines.map((line, i) => <li key={i}>{line}</li>)}
          </ul>
        )}
      </section>

      <section className="grid gap-3 sm:grid-cols-2">
        {MENUS.map((m) => (
          <Link key={m.to} to={m.to} className="rounded-lg border border-slate-200 bg-white p-4 hover:border-emerald-400">
            <p className="font-semibold">{m.label}</p>
            <p className="text-sm text-slate-500">{m.desc}</p>
          </Link>
        ))}
      </section>

      <p className="text-xs text-slate-400">
        서버 상태: API {health.data?.api ?? '?'} · DB {health.data?.db ?? '?'}
        {health.data?.mock_parts?.length > 0 && ` · mock: ${health.data.mock_parts.join(', ')}`}
        {health.error && ' · 서버 연결 실패'}
      </p>
    </div>
  )
}
