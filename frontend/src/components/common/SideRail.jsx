import { Link, NavLink } from 'react-router-dom'
import Icon from './Icon.jsx'
import ThemeToggle from './ThemeToggle.jsx'
import { NAV_ITEMS, ROUTES } from '../../constants/routes.js'

// 넓은 화면(md 이상) 왼쪽 아이콘 줄. 맨 위는 홈(U), 메뉴는 세로 가운데, 아래는 로그인·로그아웃.
// 마우스를 올리면 오른쪽에 메뉴 이름이 뜬다 (휴대폰은 아래 탭 BottomTabs)
function Tip({ children }) {
  return (
    <span className="pointer-events-none absolute left-full top-1/2 z-50 ml-3 -translate-y-1/2 whitespace-nowrap rounded-lg bg-bubble px-2.5 py-1 text-xs text-slate-800 opacity-0 shadow-lg transition-opacity group-hover:opacity-100">
      {children}
    </span>
  )
}

const itemClass = (on) =>
  `group relative flex h-12 w-12 items-center justify-center rounded-full transition-colors ${
    on ? 'bg-bubble text-slate-900' : 'text-slate-500 hover:bg-bubble/60 hover:text-slate-800'
  }`

export default function SideRail({ me, onLogout }) {
  return (
    <aside className="fixed inset-y-0 left-0 z-30 hidden w-[72px] flex-col items-center border-r border-slate-200 bg-page py-4 md:flex">
      <Link to={ROUTES.home} className="group relative mb-6 flex h-11 w-11 items-center justify-center rounded-2xl bg-emerald-600 text-lg font-bold text-white" aria-label="홈으로">
        U
        <Tip>U-Fill 홈</Tip>
      </Link>
      <nav className="flex flex-1 flex-col items-center justify-center gap-2" aria-label="메뉴">
        {NAV_ITEMS.map((item) => (
          <NavLink key={item.to} to={item.to} end={item.end} className={({ isActive }) => itemClass(isActive)} aria-label={item.label}>
            <Icon name={item.icon} />
            <Tip>{item.label}</Tip>
          </NavLink>
        ))}
      </nav>
      <div className="mb-2 h-px w-8 bg-slate-200" />
      <ThemeToggle className={`${itemClass(false)} mb-1`}>
        <Tip>밝게·어둡게</Tip>
      </ThemeToggle>
      {me ? (
        <button type="button" onClick={onLogout} className={itemClass(false)} aria-label="로그아웃">
          <Icon name="logout" />
          <Tip>{me.nickname || me.login_id}님 · 로그아웃</Tip>
        </button>
      ) : (
        <Link to={ROUTES.login} className={itemClass(false)} aria-label="로그인">
          <Icon name="login" />
          <Tip>로그인</Tip>
        </Link>
      )}
    </aside>
  )
}
