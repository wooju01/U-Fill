import { useEffect, useState } from 'react'
import { NavLink, useLocation } from 'react-router-dom'
import { MOBILE_TABS } from '../../constants/routes.js'

import Icon from './Icon.jsx'

// 휴대폰 아래 탭 (md 이상에서는 왼쪽 아이콘 줄 SideRail을 쓰므로 숨김). 어두운 화면에서는 아이콘만 (이름은 aria-label),
// 고른 탭은 밝고 살짝 커진다. '사진'은 약 봉투·알약을 고르는 시트를 연다.

// 지금 주소가 탭에 속하는지 (사진 탭은 약 봉투·알약 둘 다)
const matches = (tab, path) => (tab.match ?? [tab.to]).some((p) => path.startsWith(p))

export default function BottomTabs({ fixed = true }) {
  const { pathname } = useLocation()
  const [sheet, setSheet] = useState(false)
  useEffect(() => setSheet(false), [pathname])
  useEffect(() => {
    if (!sheet) return
    const onKey = (e) => e.key === 'Escape' && setSheet(false)
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [sheet])

  const active = MOBILE_TABS.findIndex((t) => matches(t, pathname))
  const photoTab = MOBILE_TABS.find((t) => t.children)
  const itemClass = (on) =>
    `flex flex-1 items-center justify-center py-3 transition-colors duration-200 ${on ? 'text-slate-900' : 'text-slate-500'}`
  const iconClass = (on) => `h-7 w-7 transition-transform duration-300 ease-out motion-reduce:transition-none ${on ? 'scale-110' : ''}`

  return (
    <>
      {/* 사진 고르기 시트: 바닥에서 올라오고 뒤는 어두워짐 */}
      <div
        onClick={() => setSheet(false)}
        aria-hidden="true"
        className={`fixed inset-0 z-30 bg-slate-900/40 transition-opacity duration-300 md:hidden ${sheet ? 'opacity-100' : 'pointer-events-none opacity-0'}`}
      />
      <div
        role="dialog"
        aria-label="사진으로 약 찾기"
        aria-hidden={!sheet}
        className={`fixed inset-x-0 bottom-0 z-40 rounded-t-3xl bg-panel px-4 pt-3 pb-[calc(5rem+env(safe-area-inset-bottom))] shadow-2xl transition-transform duration-300 ease-out motion-reduce:transition-none md:hidden ${sheet ? 'translate-y-0' : 'translate-y-full'}`}
      >
        <div className="mx-auto mb-3 h-1 w-10 rounded-full bg-slate-200" />
        <p className="mb-2 text-sm font-semibold text-slate-800">사진으로 약 찾기</p>
        <div className="grid grid-cols-2 gap-2">
          {photoTab?.children.map((c) => (
            <NavLink
              key={c.to}
              to={c.to}
              tabIndex={sheet ? 0 : -1}
              className="flex flex-col items-center gap-1 rounded-2xl bg-bubble px-2 py-4 text-center text-sm text-slate-700 active:scale-95 transition-transform"
            >
              <span className="text-2xl">{c.emoji}</span>
              <span className="font-medium">{c.label}</span>
              <span className="text-[11px] text-slate-500">{c.hint}</span>
            </NavLink>
          ))}
        </div>
      </div>

      <nav
        aria-label="아래 메뉴"
        className={`${fixed ? 'fixed inset-x-0 bottom-0' : 'shrink-0'} z-50 bg-page/95 pb-[env(safe-area-inset-bottom)] backdrop-blur md:hidden`}
      >
        <div className="relative flex">
          {MOBILE_TABS.map((t, i) => {
            const on = i === active || (t.children && sheet)
            return t.children ? (
              <button key={t.label} type="button" onClick={() => setSheet((v) => !v)} aria-expanded={sheet} aria-label={t.label} className={itemClass(on)}>
                <Icon name={t.icon} className={iconClass(on)} />
              </button>
            ) : (
              <NavLink key={t.to} to={t.to} aria-label={t.label} className={itemClass(on)}>
                <Icon name={t.icon} className={iconClass(on)} />
              </NavLink>
            )
          })}
        </div>
      </nav>
    </>
  )
}
