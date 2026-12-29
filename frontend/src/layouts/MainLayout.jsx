import { useEffect, useState } from 'react'
import { Link, Outlet, useLocation, useNavigate } from 'react-router-dom'
import BottomTabs from '../components/common/BottomTabs.jsx'
import DisclaimerBanner from '../components/common/DisclaimerBanner.jsx'
import SideRail from '../components/common/SideRail.jsx'
import ThemeToggle from '../components/common/ThemeToggle.jsx'
import { ROUTES } from '../constants/routes.js'
import { fetchMe, getToken, logout } from '../api'

// 공통 레이아웃 (2026-12-24 어두운 화면): 넓은 화면은 왼쪽 아이콘 줄(SideRail), 휴대폰은 위 제목 줄 + 아래 탭(BottomTabs).
// 안내 문구는 화면 위에 얇게 고정. AI 채팅은 제 머리줄이 있어 휴대폰 제목 줄을 숨기고 남은 화면을 꽉 채운다
export default function MainLayout() {
  const location = useLocation()
  const navigate = useNavigate()
  const [me, setMe] = useState(null)
  const fullScreen = location.pathname === ROUTES.chat
  // 알약·약봉투 검색·약국/병원 찾기(지도 + 목록)·약 검색(결과 + 조합확인 목록)은 나란히 두어서 넓게
  const wide = [ROUTES.photo, ROUTES.pharmacies, ROUTES.search].includes(location.pathname)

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
    <div className={fullScreen ? 'flex h-dvh flex-col overflow-hidden md:pl-[72px]' : 'min-h-screen overflow-x-clip md:pl-[72px]'}>
      <SideRail me={me} onLogout={handleLogout} />
      <div className="sticky top-0 z-20">
        {/* 휴대폰: 가운데 'U-Fill'(홈), 로그아웃은 오른쪽에 작게. 채팅은 제 머리줄을 쓴다 */}
        {!fullScreen && (
          <header className="relative flex justify-center bg-page/95 px-4 py-3 backdrop-blur md:hidden">
            <ThemeToggle className="absolute inset-y-0 left-2 my-auto flex h-9 w-9 items-center justify-center rounded-full text-slate-500 hover:bg-bubble" />
            <Link to={ROUTES.home} title="홈으로" className="text-lg font-bold text-slate-900">U-Fill</Link>
            <div className="absolute inset-y-0 right-2 flex items-center text-xs">
              {me ? (
                <button onClick={handleLogout} className="rounded-full px-3 py-1 text-slate-500 hover:bg-bubble">로그아웃</button>
              ) : (
                <Link to={ROUTES.login} className="rounded-full px-3 py-1 text-emerald-400">로그인</Link>
              )}
            </div>
          </header>
        )}
        <DisclaimerBanner />
      </div>
      {/* AI 채팅은 좌우 여백 없이 남은 화면을 꽉 채운다 */}
      <main className={fullScreen ? 'min-h-0 flex-1' : `mx-auto ${wide ? 'max-w-7xl' : 'max-w-4xl'} px-3 pt-6 pb-24 min-[400px]:px-4 md:pb-6`}>
        <Outlet />
      </main>
      {/* 채팅은 화면 높이를 꽉 쓰는 세로 배치라 탭도 그 흐름 맨 아래에, 다른 화면은 바닥에 고정 */}
      <BottomTabs fixed={!fullScreen} />
    </div>
  )
}
