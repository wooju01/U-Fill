import { NavLink, Outlet } from 'react-router-dom'
import DisclaimerBanner from './DisclaimerBanner.jsx'

const NAV = [
  { to: '/', label: '홈', end: true },
  { to: '/search', label: '약 검색' },
  { to: '/my-meds', label: '내 약 목록' },
  { to: '/envelope', label: '약 봉투 사진' },
  { to: '/interactions', label: '조합 확인' },
  { to: '/schedule', label: '하루 일정' },
]

// 공통 레이아웃: 헤더(메뉴) + 안내 문구 + 화면 내용
export default function Layout() {
  return (
    <div className="min-h-screen">
      <header className="border-b border-slate-200 bg-white">
        <div className="mx-auto flex max-w-4xl flex-wrap items-center gap-x-6 gap-y-2 px-4 py-3">
          <span className="text-lg font-bold text-emerald-700">U-Fill</span>
          <nav className="flex flex-wrap gap-1 text-sm">
            {NAV.map((item) => (
              <NavLink
                key={item.to}
                to={item.to}
                end={item.end}
                className={({ isActive }) =>
                  `rounded px-2 py-1 ${isActive ? 'bg-emerald-100 text-emerald-800' : 'text-slate-600 hover:bg-slate-100'}`
                }
              >
                {item.label}
              </NavLink>
            ))}
          </nav>
        </div>
      </header>
      <DisclaimerBanner />
      <main className="mx-auto max-w-4xl px-4 py-6">
        <Outlet />
      </main>
    </div>
  )
}
