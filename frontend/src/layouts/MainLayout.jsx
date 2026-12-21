import { useEffect, useState } from 'react'
import { Link, NavLink, Outlet, useLocation, useNavigate } from 'react-router-dom'
import DisclaimerBanner from '../components/common/DisclaimerBanner.jsx'
import { NAV_ITEMS, ROUTES } from '../constants/routes.js'
import { fetchMe, getToken, logout } from '../api'

// 공통 레이아웃: 헤더(메뉴 + 로그인 상태) + 안내 문구 + 화면 내용.
// 헤더와 안내 문구는 화면 위에 고정(sticky)해 스크롤해도 항상 보인다 (AI 채팅 화면이 길어도 메뉴가 보이게)
export default function MainLayout() {
  const location = useLocation()
  const navigate = useNavigate()
  const [me, setMe] = useState(null)
  const fullScreen = location.pathname === ROUTES.chat
  // 약 봉투·약국/병원 찾기(지도 + 목록)·약 검색(결과 + 조합확인 목록)은 나란히 두어서 넓게
  const wide = [ROUTES.envelope, ROUTES.pharmacies, ROUTES.search].includes(location.pathname)

  // 화면이 바뀔 때마다 로그인 상태를 다시 확인한다
  useEffect(() => {
    if (!getToken()) {
      setMe(null)
      return
    }
    fetchMe()
      .then((body) => setMe(body.user))
      .catch(() => {
        logout()
        setMe(null)
      })
  }, [location.pathname])

  async function handleLogout() {
    await logout()
    setMe(null)
    navigate(ROUTES.home)
  }

  return (
    /* w-screen breakout이 스크롤바 폭만큼 삐져나와도 페이지 가로스크롤이 안 생기게 clip (sticky 유지) */
    <div className={fullScreen ? 'flex h-dvh flex-col overflow-hidden' : 'min-h-screen overflow-x-clip'}>
      <div className="sticky top-0 z-20 shadow-sm">
      <header className="border-b border-slate-200 bg-white">
        <div className="mx-auto flex max-w-4xl flex-wrap items-center gap-x-6 gap-y-2 px-4 py-3">
          <Link to={ROUTES.home} title="홈으로" className="text-lg font-bold text-emerald-700">
            U-Fill
          </Link>
          <nav className="flex flex-wrap gap-1 text-sm">
            {NAV_ITEMS.map((item) => (
              <NavLink
                key={item.to}
                to={item.to}
                className={({ isActive }) =>
                  `rounded px-2 py-1 ${isActive ? 'bg-emerald-100 text-emerald-800' : 'text-slate-600 hover:bg-slate-100'}`
                }
              >
                {item.label}
              </NavLink>
            ))}
          </nav>
          <div className="ml-auto text-sm">
            {me ? (
              <span className="flex items-center gap-2 text-slate-600">
                {me.nickname || me.login_id}님
                <button onClick={handleLogout} className="rounded px-2 py-1 text-slate-500 hover:bg-slate-100">
                  로그아웃
                </button>
              </span>
            ) : (
              <Link to={ROUTES.login} className="rounded px-2 py-1 text-emerald-700 hover:bg-emerald-50">
                로그인
              </Link>
            )}
          </div>
        </div>
      </header>
      <DisclaimerBanner />
      </div>
      {/* AI 채팅은 좌우 여백 없이 남은 화면을 꽉 채운다 */}
      <main className={fullScreen ? 'min-h-0 flex-1' : `mx-auto ${wide ? 'max-w-7xl' : 'max-w-4xl'} px-4 py-6`}>
        <Outlet />
      </main>
    </div>
  )
}
