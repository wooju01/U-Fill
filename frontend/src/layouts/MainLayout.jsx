import { NavLink, Outlet } from 'react-router-dom'
import DisclaimerBanner from '../components/common/DisclaimerBanner.jsx'
import { NAV_ITEMS } from '../constants/routes.js'

// 공통 레이아웃: 헤더(메뉴) + 안내 문구 + 화면 내용.
// 헤더와 안내 문구는 화면 위에 고정(sticky)해 스크롤해도 항상 보인다. 흐름 안에 있어 본문을 가리지 않는다
export default function MainLayout() {
  return (
    <div className="min-h-screen">
      <div className="sticky top-0 z-20 shadow-sm">
      <header className="border-b border-slate-200 bg-white">
        <div className="mx-auto flex max-w-4xl flex-wrap items-center gap-x-6 gap-y-2 px-4 py-3">
          <span className="text-lg font-bold text-emerald-700">U-Fill</span>
          <nav className="flex flex-wrap gap-1 text-sm">
            {NAV_ITEMS.map((item) => (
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
      </div>
      <main className="mx-auto max-w-4xl px-4 py-6">
        <Outlet />
      </main>
    </div>
  )
}
