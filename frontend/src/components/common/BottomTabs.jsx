import { useEffect, useState } from 'react'
import { NavLink, useLocation } from 'react-router-dom'
import { MOBILE_TABS } from '../../constants/routes.js'

// 휴대폰 아래 탭 (md 이상에서는 위 메뉴를 쓰므로 숨김).
// 고른 탭 위의 초록 막대가 미끄러져 옮겨 가고, 아이콘이 살짝 커진다. '사진'은 약 봉투·알약을 고르는 시트를 연다.

const ICONS = {
  search: (
    <>
      <circle cx="11" cy="11" r="7" />
      <path d="m20 20-3.5-3.5" />
    </>
  ),
  chat: <path d="M4 5h16v11H8l-4 4V5Z" />,
  camera: (
    <>
      <path d="M4 8h3l2-3h6l2 3h3v11H4V8Z" />
      <circle cx="12" cy="13" r="3.5" />
    </>
  ),
  pin: (
    <>
      <path d="M12 21s-7-6.5-7-12a7 7 0 0 1 14 0c0 5.5-7 12-7 12Z" />
      <circle cx="12" cy="9" r="2.5" />
    </>
  ),
  user: (
    <>
      <circle cx="12" cy="8" r="4" />
      <path d="M4 21c1-4.5 4.5-6.5 8-6.5s7 2 8 6.5" />
    </>
  ),
}

function Icon({ name, className = '' }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" className={`h-6 w-6 ${className}`} aria-hidden="true">
      {ICONS[name]}
    </svg>
  )
}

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
    `flex flex-1 flex-col items-center justify-center gap-0.5 pt-2 pb-1.5 text-[11px] transition-colors duration-200 ${on ? 'font-semibold text-emerald-700' : 'text-slate-500'}`
  const iconClass = (on) => `transition-transform duration-300 ease-out motion-reduce:transition-none ${on ? '-translate-y-0.5 scale-110' : ''}`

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
        className={`fixed inset-x-0 bottom-0 z-40 rounded-t-2xl bg-white px-4 pt-3 pb-[calc(5rem+env(safe-area-inset-bottom))] shadow-2xl transition-transform duration-300 ease-out motion-reduce:transition-none md:hidden ${sheet ? 'translate-y-0' : 'translate-y-full'}`}
      >
        <div className="mx-auto mb-3 h-1 w-10 rounded-full bg-slate-200" />
        <p className="mb-2 text-sm font-semibold text-slate-800">사진으로 약 찾기</p>
        <div className="grid grid-cols-2 gap-2">
          {photoTab?.children.map((c) => (
            <NavLink
              key={c.to}
              to={c.to}
              tabIndex={sheet ? 0 : -1}
              className="flex flex-col items-center gap-1 rounded-xl border border-slate-200 px-2 py-4 text-center text-sm text-slate-700 active:scale-95 transition-transform"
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
        className={`${fixed ? 'fixed inset-x-0 bottom-0' : 'shrink-0'} z-50 border-t border-slate-200 bg-white/95 pb-[env(safe-area-inset-bottom)] backdrop-blur md:hidden`}
      >
        <div className="relative flex">
          {/* 고른 탭 위 초록 막대: 탭을 옮기면 미끄러져 간다 */}
          {active >= 0 && (
            <span
              className="absolute top-0 left-0 h-0.5 rounded-full bg-emerald-600 transition-transform duration-300 ease-out motion-reduce:transition-none"
              style={{ width: `${100 / MOBILE_TABS.length}%`, transform: `translateX(${active * 100}%)` }}
            />
          )}
          {MOBILE_TABS.map((t, i) => {
            const on = i === active || (t.children && sheet)
            return t.children ? (
              <button key={t.label} type="button" onClick={() => setSheet((v) => !v)} aria-expanded={sheet} className={itemClass(on)}>
                <Icon name={t.icon} className={iconClass(on)} />
                {t.label}
              </button>
            ) : (
              <NavLink key={t.to} to={t.to} className={itemClass(on)}>
                <Icon name={t.icon} className={iconClass(on)} />
                {t.label}
              </NavLink>
            )
          })}
        </div>
      </nav>
    </>
  )
}
