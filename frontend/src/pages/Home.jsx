import { Link } from 'react-router-dom'
import { getHealth } from '../api/health.js'
import { getSummary } from '../api/summary.js'
import { useApi } from '../api/useApi.js'
import { ErrorMessage, Loading } from '../components/Status.jsx'

const MENUS = [
  { to: '/search', title: '약 검색', desc: '사람 약·동물용 약·건강기능식품 (F02~F04, F06)' },
  { to: '/my-meds', title: '내 약 목록', desc: '복용 중인 약 등록·조회 (F01)' },
  { to: '/envelope', title: '약 봉투 사진', desc: '사진에서 약 이름 추출 (F05)' },
  { to: '/interactions', title: '조합 확인', desc: '병용금기·효능군 중복 (F08, F09)' },
  { to: '/schedule', title: '하루 일정', desc: '처방대로 시간대 정리 (F11)' },
]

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
            <p className="font-semibold">{m.title}</p>
            <p className="text-sm text-slate-500">{m.desc}</p>
          </Link>
        ))}
      </section>

      <p className="text-xs text-slate-400">
        서버 상태: API {health.data?.api ?? '?'} · DB {health.data?.db ?? '?'}
        {health.data?.use_mock && ' · mock 모드'}
        {health.error && ' · 서버 연결 실패'}
      </p>
    </div>
  )
}
