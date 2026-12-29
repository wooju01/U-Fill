import { NavLink, useLocation } from 'react-router-dom'
import { MOBILE_TABS } from '../../constants/routes.js'

import Icon from './Icon.jsx'

// 휴대폰 아래 탭 (md 이상에서는 왼쪽 아이콘 줄 SideRail을 쓰므로 숨김). 어두운 화면에서는 아이콘만 (이름은 aria-label),
// 고른 탭은 밝고 살짝 커진다. '사진'은 알약·약봉투 검색 화면으로 바로 간다 (예전엔 약 봉투·알약을 고르는 시트를 열었음).

// 지금 주소가 탭에 속하는지
const matches = (tab, path) => (tab.match ?? [tab.to]).some((p) => path.startsWith(p))

export default function BottomTabs({ fixed = true }) {
  const { pathname } = useLocation()
  const active = MOBILE_TABS.findIndex((t) => matches(t, pathname))
  const itemClass = (on) =>
    `flex flex-1 items-center justify-center py-3 transition-colors duration-200 ${on ? 'text-slate-900' : 'text-slate-500'}`
  const iconClass = (on) => `h-7 w-7 transition-transform duration-300 ease-out motion-reduce:transition-none ${on ? 'scale-110' : ''}`

  return (
    <nav
      aria-label="아래 메뉴"
      className={`${fixed ? 'fixed inset-x-0 bottom-0' : 'shrink-0'} z-50 bg-page/95 pb-[env(safe-area-inset-bottom)] backdrop-blur md:hidden`}
    >
      <div className="relative flex">
        {MOBILE_TABS.map((t, i) => (
          <NavLink key={t.to} to={t.to} aria-label={t.label} className={itemClass(i === active)}>
            <Icon name={t.icon} className={iconClass(i === active)} />
          </NavLink>
        ))}
      </div>
    </nav>
  )
}
