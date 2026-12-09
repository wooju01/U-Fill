import { useState, useRef, useEffect, useLayoutEffect, useMemo } from 'react'
import { TIME_SLOTS } from '../../constants/drugs.js'

const DAY_MS = 86400000

// 줌: 복용 칸 한 칸의 높이 px를 슬라이더로 조절한다 (16~110, 기본 96)
const ZOOM_MIN_PX = 16
const ZOOM_MAX_PX = 110
const ZOOM_DEFAULT_PX = 96

// 복용 칸별 색 (칸 머리글 공용. 격자 배경은 아래 가로 그라데이션 한 장으로 이어 그린다)
const SLOT_TINT = [
  { text: 'text-amber-600' }, // 아침
  { text: 'text-sky-600' }, // 점심
  { text: 'text-violet-600' }, // 저녁
  { text: 'text-indigo-600' }, // 자기전
]

// 약 블록 단일 색 (잔잔한 회색. 조제일별 구분을 없애고 하나로 통일한다)
const BLOCK = { bg: 'bg-slate-200', border: 'border-slate-300', text: 'text-slate-700' }

// YYYYMMDD → Date. 대시·점·슬래시가 섞인 실파일 값도 받는다 (숫자以外 제거)
export function parseDay(yyyymmdd) {
  const digits = String(yyyymmdd ?? '').replace(/\D/g, '')
  if (!/^\d{8}$/.test(digits)) return null
  const y = +digits.slice(0, 4)
  const m = +digits.slice(4, 6)
  const d = +digits.slice(6, 8)
  if (m < 1 || m > 12 || d < 1 || d > 31) return null
  const dt = new Date(y, m - 1, d)
  if (dt.getFullYear() !== y || dt.getMonth() !== m - 1 || dt.getDate() !== d) return null
  return dt
}

export function todayMidnight() {
  const d = new Date()
  d.setHours(0, 0, 0, 0)
  return d
}

// doses_daily 기반: 하루 N회 → 복용 칸(아침·점심·저녁·자기전) 추정
function dosesToSlots(dosesDailyStr) {
  const n = parseInt(dosesDailyStr, 10)
  if (!n || n < 1) return ['아침']
  if (n === 1) return ['아침']
  if (n === 2) return ['아침', '저녁']
  if (n === 3) return ['아침', '점심', '저녁']
  return [...TIME_SLOTS]
}

export default function TodayTimeline({ items, jump }) {
  const [zoomPx, setZoomPx] = useState(ZOOM_DEFAULT_PX)
  // 가상 스크롤 창: 오늘 기준 며칠(기본 3일)만 그리고 스크롤하면 자동으로 늘어난다
  const [winStart, setWinStart] = useState(() => todayMidnight().getTime() - DAY_MS)
  const [winDays, setWinDays] = useState(3)
  // 화면에 보이는 날 범위 (행은 이 안에 든 약만 둔다)
  const [visRange, setVisRange] = useState(null)
  const rafRef = useRef(0)
  const animRef = useRef(0)
  // 점프 목표 시각(ms). 오늘이든 약 블록이든 여기로 스크롤한다
  const jumpRef = useRef(null)
  // 점프 시작 순간 화면 (창이 바뀌어도 이 화면을 먼저 유지한다)
  const viewRef = useRef(null)
  const lastJumpN = useRef(null)
  const scrollRef = useRef(null)
  const adjustRef = useRef(0)
  const lockRef = useRef(false)

  const today = todayMidnight()

  // 조제일자가 있는 약만 표시 (매 렌더 다시 만들지 않는다)
  const periodMeds = useMemo(() => items
    .map((m) => {
      const start = parseDay(m.dispense_date)
      const total = parseInt(m.days_total, 10)
      if (!start || !(total >= 1 && total <= 3650)) return null
      // 비정상 조제일자(오늘 기준 ±30년 밖)는 차트에서 뺀다 (9999년 같은 값이 트랙을 수백만 px로 불리기 때문)
      if (start.getFullYear() < today.getFullYear() - 30 || start.getFullYear() > today.getFullYear() + 30) return null

      // 복용 칸(아침·점심·저녁·자기전): 직접 등록분은 time_slots, 가져오기분은 1일투여횟수로 추정
      let doseSlots
      if (m.time_slots && m.time_slots.length > 0) {
        doseSlots = TIME_SLOTS.filter((s) => m.time_slots.includes(s))
        if (!doseSlots.length) doseSlots = ['아침']
      } else {
        doseSlots = dosesToSlots(m.doses_daily)
      }

      const end = new Date(start.getTime() + (total - 1) * DAY_MS)
      if (isNaN(end)) return null
      return { med: m, start, end, total, doseSlots }
    })
    .filter(Boolean)
    .sort((a, b) => a.start - b.start), [items])

  // 가상 창의 양끝 한계: 데이터 전체 + 오늘 + 앞뒤 30일 (그 밖으로는 늘어나지 않는다)
  let dataMinTime = today.getTime()
  let dataMaxTime = today.getTime()
  periodMeds.forEach((p) => {
    const s = p.start.getTime()
    const e = p.end.getTime()
    if (s < dataMinTime) dataMinTime = s
    if (e > dataMaxTime) dataMaxTime = e
  })
  const boundMin = Math.min(dataMinTime, today.getTime()) - 30 * DAY_MS
  const boundMax = Math.max(dataMaxTime, today.getTime()) + 30 * DAY_MS + DAY_MS

  // 하루를 아침·점심·저녁·자기전 4칸으로 나눈다 (시간 개념 대신 복용 칸 개념)
  const midnightOf = (date) => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime()
  const totalDays = winDays
  const totalSlots = totalDays * TIME_SLOTS.length
  // 줌은 칸 높이로 조절한다. 시간은 위→아래로 흐르고 약은 열로 둔다
  const SLOT_PX = zoomPx
  const trackH = totalSlots * SLOT_PX
  // 약 열 너비는 이름 길이에 맞춘다 (짧으면 좁게, 20자급만 …으로 자른다)
  // 왼쪽 눈금은 날짜 칸 + 복용 칸 두 칸으로 나눈다
  const COL_MIN_PX = 84
  const COL_MAX_PX = 180
  const DATE_PX = 46
  const SLOTG_PX = 40
  const GUTTER_PX = DATE_PX + SLOTG_PX
  const HEAD_PX = 24
  const dayIdxOf = (date) => Math.round((midnightOf(date) - winStart) / DAY_MS)
  const yOfSlot = (dayIdx, slotIdx) => (dayIdx * TIME_SLOTS.length + slotIdx) * SLOT_PX
  const dayList = useMemo(
    () => Array.from({ length: totalDays }, (_, i) => new Date(winStart + i * DAY_MS)),
    [winStart, totalDays],
  )
  const todayDayIdx = dayIdxOf(today)
  // 현재 시각의 하루 안 위치 (0~4칸). 빨간선은 여기 둔다
  const nowFrac = (() => { const n = new Date(); return ((n.getHours() * 60 + n.getMinutes()) / 1440) * TIME_SLOTS.length })()
  const todayLineY = (todayDayIdx * TIME_SLOTS.length + nowFrac) * SLOT_PX
  const winEnd = winStart + winDays * DAY_MS
  // 화면에 보이는 날에 든 약만 열로 둔다
  const visLo = visRange ? visRange.lo : 0
  const visHi = visRange ? visRange.hi : totalDays - 1
  const shownMeds = useMemo(
    () => periodMeds.filter(({ start, end }) => dayIdxOf(start) <= visHi && dayIdxOf(end) >= visLo),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [periodMeds, winStart, visRange, totalDays],
  )
  // 열 너비·왼쪽 위치 (이름 글자 수 × 11px + 여백, 84~180px)
  const medName = (med) => med.product_name || med.drug_name
  const [colW, colX] = useMemo(() => {
    const w = shownMeds.map(({ med }) => Math.min(COL_MAX_PX, Math.max(COL_MIN_PX, [...medName(med)].length * 11 + 16)))
    const x = []
    w.reduce((acc, v, i) => { x[i] = acc; return acc + v }, 0)
    return [w, x]
  }, [shownMeds])
  // 보이는 창 안 복용 칸 모으기 + 이어지는 칸 합치기 (렌더마다 다시 계산하지 않는다)
  const rowModels = useMemo(() => shownMeds.map(({ med, start, end, total, doseSlots }) => {
    const name = medName(med)
    const tip = `${name} · ${start.getFullYear()}.${start.getMonth() + 1}.${start.getDate()} 조제 · ${total}일분`
    const cells = []
    const lo = Math.max(0, dayIdxOf(start))
    const hi = Math.min(totalDays - 1, dayIdxOf(end))
    for (let i = lo; i <= hi; i++) {
      const day = dayList[i]
      doseSlots.forEach((slot) => {
        const si = TIME_SLOTS.indexOf(slot)
        if (si >= 0) cells.push({ abs: i * TIME_SLOTS.length + si, day, slot })
      })
    }
    cells.sort((a, b) => a.abs - b.abs)
    const runs = []
    cells.forEach((c) => {
      const last = runs[runs.length - 1]
      if (last && c.abs === last.endAbs + 1) {
        last.endAbs = c.abs
        last.endDay = c.day
        last.endSlot = c.slot
      } else {
        runs.push({ startAbs: c.abs, endAbs: c.abs, startDay: c.day, startSlot: c.slot, endDay: c.day, endSlot: c.slot })
      }
    })
    return { med, name, tip, runs }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }), [shownMeds, dayList, winStart, totalDays])

  // 무한 스크롤: 끝에 닿으면 14일씩 붙이고, 창이 MAX를 넘으면 반대편을 잘라낸다
  const EXTEND_DAYS = 14
  const MAX_WIN_DAYS = 90
  function extendWindow(dir) {
    if (dir < 0) {
      const add = Math.min(EXTEND_DAYS, Math.round((winStart - boundMin) / DAY_MS))
      if (add <= 0) return false
      const trim = Math.max(0, winDays + add - MAX_WIN_DAYS)
      adjustRef.current = add * TIME_SLOTS.length * SLOT_PX
      setWinStart(winStart - add * DAY_MS)
      setWinDays(winDays + add - trim)
      return true
    }
    const add = Math.min(EXTEND_DAYS, Math.round((boundMax - winEnd) / DAY_MS))
    if (add <= 0) return false
    const trim = Math.max(0, winDays + add - MAX_WIN_DAYS)
    if (trim > 0) {
      adjustRef.current = -trim * TIME_SLOTS.length * SLOT_PX
      setWinStart(winStart + trim * DAY_MS)
    }
    setWinDays(winDays + add - trim)
    return true
  }
  // 화면에 보이는 날을 다시 계산한다 (열은 보이는 날에 든 약만 둔다)
  function updateVisible() {
    const el = scrollRef.current
    if (!el) return
    const dayH = TIME_SLOTS.length * SLOT_PX
    const lo = Math.max(0, Math.floor(el.scrollTop / dayH))
    const hi = Math.min(totalDays - 1, Math.ceil((el.scrollTop + el.clientHeight) / dayH) - 1)
    setVisRange((prev) => (prev && prev.lo === lo && prev.hi === hi ? prev : { lo, hi }))
  }
  function cancelAnim() {
    if (animRef.current) {
      cancelAnimationFrame(animRef.current)
      animRef.current = 0
    }
  }
  function easeInOutQuart(t) {
    return t < 0.5 ? 8 * t * t * t * t : 1 - ((-2 * t + 2) ** 4) / 2
  }
  // 점프 이동: easeInOutQuart로 천천히, 끝점은 정확히 고정한다
  function animateScrollTo(el, target) {
    cancelAnim()
    const from = el.scrollTop
    const dist = target - from
    if (Math.abs(dist) <= 1) return
    const duration = Math.min(2400, 800 + Math.abs(dist) / 5)
    const t0 = performance.now()
    const step = (now) => {
      const t = Math.min(1, (now - t0) / duration)
      el.scrollTop = from + dist * easeInOutQuart(t)
      if (t < 1) {
        animRef.current = requestAnimationFrame(step)
      } else {
        animRef.current = 0
        el.scrollTop = target
        updateVisible()
      }
    }
    animRef.current = requestAnimationFrame(step)
  }
  function handleScroll() {
    const el = scrollRef.current
    // 애니메이션 중에는 확장을 멈춘다 (끝점이 흐트러지지 않게)
    if (el && !lockRef.current && !animRef.current) {
      const near = Math.max(200, el.clientHeight * 0.75)
      let grown = false
      if (el.scrollTop < near) grown = extendWindow(-1)
      else if (el.scrollTop + el.clientHeight > el.scrollHeight - near) grown = extendWindow(1)
      lockRef.current = grown
    }
    if (!rafRef.current) rafRef.current = requestAnimationFrame(() => { rafRef.current = 0; updateVisible() })
  }
  // 날짜를 붙이거나 잘라내면 밀린 만큼 스크롤을 보정한다.
  // 트랙이 뷰포트보다 짧으면 스크롤 자체가 안 생겨서 확장도 못 하니, 한계 안에서 양쪽으로 미리 늘린다
  // 점프 시작 순간 화면을 저장한다 (창이 바뀌어도 그리기 전에 이 화면으로 되돌린다)
  function snapshotView() {
    const el = scrollRef.current
    if (!el) return null
    return { winStart, dayH: TIME_SLOTS.length * SLOT_PX, scroll: el.scrollTop, w: el.clientHeight }
  }
  // 점프: 창을 통째로 옮기지 않고 지금 화면에서 목표까지 다리를 놓는다.
  // 다리 위를 미끄러지니 미리 끊겨 보이지 않는다
  const BRIDGE_MAX_DAYS = 800
  function computeBridge(t) {
    const el = scrollRef.current
    const dayH = TIME_SLOTS.length * SLOT_PX
    const half = el ? Math.max(1, Math.ceil(el.clientHeight / 2 / dayH)) + 1 : 2
    const tAbs = Math.round(t / DAY_MS)
    const winAbs = Math.round(winStart / DAY_MS)
    let lo = tAbs - half
    let hi = tAbs + half
    if (el) {
      lo = Math.min(lo, winAbs + Math.floor(el.scrollTop / dayH))
      hi = Math.max(hi, winAbs + Math.ceil((el.scrollTop + el.clientHeight) / dayH))
    }
    lo = Math.max(Math.round(boundMin / DAY_MS), lo)
    hi = Math.min(Math.round(boundMax / DAY_MS), hi)
    if (hi - lo > BRIDGE_MAX_DAYS || lo >= hi) {
      // 너무 멀면 목표 근처 창으로 대신한다
      return { ns: t - half * DAY_MS, nd: Math.max(winDays, half * 2 + 1) }
    }
    return { ns: lo * DAY_MS, nd: hi - lo }
  }
  // 창 예약 + 점프 예약. 창이 하나도 안 바뀌면 리렌더가 안 일어나 점프가 유실되니 바로 미끄러진다.
  // 창이 바뀌면 true를 돌려준다 (점프는 바뀐 창으로 다시 그려진 다음 패스에 실행한다)
  function scheduleJump(t, ns, nd, px) {
    const curPx = TIME_SLOTS.length * SLOT_PX
    const changed = ns !== winStart || nd !== winDays || (px != null && px !== curPx)
    if (changed) viewRef.current = snapshotView()
    setWinStart(ns)
    setWinDays(nd)
    if (!changed) {
      glideTo(t)
      return false
    }
    jumpRef.current = t
    return true
  }
  // 지금 창 기준으로 목표까지 직접 미끄러진다 (창이 이미 잡혀 있을 때만)
  function glideTo(t) {
    const el = scrollRef.current
    if (!el) return
    const idx = dayIdxOf(new Date(t))
    if (idx < 0 || idx >= totalDays) return
    const y = midnightOf(new Date(t)) === midnightOf(today) ? todayLineY : yOfSlot(idx, 0)
    animateScrollTo(el, Math.max(0, y - el.clientHeight / 2))
  }
  function bridgeTo(t) {
    const { ns, nd } = computeBridge(t)
    scheduleJump(t, ns, nd)
  }
  function goToday() {
    bridgeTo(today.getTime())
  }
  // 의존 배열을 일부러 두지 않는다. 점프 순서(창 예약 → 다음 패스 실행)가 매 커밋 실행에 걸려 있어
  // 배열을 달면 낡은 클로저로 창을 재고 점프가 유실된다. 같은 값 setState는 나가떨어지니 루프는 없다.
  useLayoutEffect(() => {
    lockRef.current = false
    const el = scrollRef.current
    // 아래 목록 점프({t, n})는 그리기 전에 여기서 다리를 놓는다.
    // 창이 바뀌면 이 패스에서 뛰지 않고 바뀐 창으로 다시 그려진 다음 패스에 뛴다
    // (옛 창으로 재면 목표가 창 밖에 있어 점프가 유실되기 때문)
    if (jump && jump.n !== lastJumpN.current) {
      lastJumpN.current = jump.n
      const { ns, nd } = computeBridge(jump.t)
      if (scheduleJump(jump.t, ns, nd)) return
    }
    if (el && adjustRef.current) {
      el.scrollTop += adjustRef.current
      adjustRef.current = 0
    }
    // 시작 순간과 창이 달라졌으면 그리기 전에 화면을 되돌린다 (순간이동 방지)
    if (el && viewRef.current) {
      const v = viewRef.current
      const newDayH = TIME_SLOTS.length * SLOT_PX
      if (winStart !== v.winStart || newDayH !== v.dayH) {
        viewRef.current = null
        const centerT = v.winStart + ((v.scroll + v.w / 2) / v.dayH) * DAY_MS
        el.scrollTop = ((centerT - winStart) / DAY_MS) * newDayH - el.clientHeight / 2
      }
    }
    // 트랙이 뷰포트보다 짧으면 먼저 늘린다. 점프 대기 중이면 넓어진 다음 패스에 점프한다
    let grew = false
    if (el && el.scrollHeight <= el.clientHeight + 100) {
      const preAdd = Math.min(EXTEND_DAYS, Math.round((winStart - boundMin) / DAY_MS))
      const postAdd = Math.min(EXTEND_DAYS, Math.round((boundMax - winEnd) / DAY_MS))
      if ((preAdd > 0 || postAdd > 0) && winDays + preAdd + postAdd <= MAX_WIN_DAYS) {
        if (preAdd > 0) {
          adjustRef.current = preAdd * TIME_SLOTS.length * SLOT_PX
          setWinStart(winStart - preAdd * DAY_MS)
        }
        setWinDays(winDays + preAdd + postAdd)
        grew = true
      }
    }
    if (el && jumpRef.current != null && !grew) {
      const t = jumpRef.current
      jumpRef.current = null
      glideTo(t)
    }
    // 창이 바뀌면 보이는 날도 다시 계산한다 (바뀐 게 없으면 그대둔다)
    updateVisible()
  })
  // 처음에는 오늘(없으면 가장 가까운 데이터)이 보이게 둔다. 점프는 넓어진 다음 패스에 실행된다
  useEffect(() => {
    const anchor = periodMeds.length
      ? Math.min(Math.max(today.getTime(), dataMinTime), dataMaxTime)
      : today.getTime()
    bridgeTo(anchor)
    return () => cancelAnim()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // 슬라이더로 칸 높이를 바꾼다. 창은 그대로 두고 화면 중심 날짜를 유지한다
  function rescaleZoom(px) {
    cancelAnim()
    viewRef.current = snapshotView()
    setZoomPx(px)
  }

  if (periodMeds.length === 0) {
    return (
      <div className="rounded-lg border border-slate-200 bg-white p-6 text-center">
        <p className="text-sm text-slate-400">조제일자가 등록된 약이 없습니다.</p>
        <p className="mt-1 text-xs text-slate-300">약 가져오기(F01 import)로 등록하면 타임라인에 표시됩니다.</p>
      </div>
    )
  }

  return (
    /* 시간축이 세로로 흐른다. 옆에 목록이 붙으니 자기 칸 너비에 맞춘다. 행 높이에 맞춰 늘어난다 */
    <div className="h-full w-full rounded-lg border border-emerald-200 bg-white shadow-sm lg:flex lg:min-h-0 lg:flex-col">
      {/* 줌 슬라이더 + 오늘 버튼 (가운데) */}
      <div className="flex shrink-0 flex-wrap items-center justify-center gap-2 px-4 pt-3 pb-1">
        <span className="text-sm text-slate-400" aria-hidden>−</span>
        <input
          type="range"
          min={ZOOM_MIN_PX}
          max={ZOOM_MAX_PX}
          step={2}
          value={zoomPx}
          onChange={(e) => rescaleZoom(+e.target.value)}
          title="칸 높이"
          aria-label="타임라인 확대·축소"
          className="w-48 accent-emerald-600"
        />
        <span className="text-sm text-slate-400" aria-hidden>＋</span>
        <button
          onClick={goToday}
          className="rounded-md border border-emerald-300 bg-white px-3 py-1.5 text-sm font-medium text-emerald-700 hover:bg-emerald-50"
        >
          오늘
        </button>
      </div>

      {/* 타임라인: 세로 스크롤 (시간이 위→아래로 흐르고 페이지를 가득 채운다. 직접 밀면 점프 애니메이션 취소) */}
      <div ref={scrollRef} onScroll={handleScroll} onWheel={cancelAnim} onTouchStart={cancelAnim} className="min-h-[320px] flex-1 overflow-auto pb-2 lg:min-h-0">
        <div style={{ height: `${HEAD_PX + trackH}px` }} className="relative w-max min-w-full select-none">
          {/* 약 이름 머리글 (위 고정) */}
          <div className="sticky top-0 z-30 flex border-b border-slate-200 bg-white" style={{ height: `${HEAD_PX}px` }}>
            <div className="sticky left-0 z-40 shrink-0 bg-white" style={{ width: `${GUTTER_PX}px` }} />
            {shownMeds.map(({ med }, colIdx) => {
              const name = medName(med)
              return (
                <div
                  key={med.id}
                  className="flex shrink-0 items-center justify-center overflow-hidden px-1 text-[10px] font-semibold text-slate-600"
                  style={{ width: `${colW[colIdx]}px` }}
                  title={name}
                >
                  <span className="truncate">{name}</span>
                </div>
              )
            })}
          </div>

          {/* 본문: 복용 칸이 세로로 쌓인다 */}
          <div className="relative" style={{ height: `${trackH}px` }}>
            {/* 왼쪽 눈금 (날짜 칸 + 복용 칸, 왼쪽 고정) */}
            <div className="sticky left-0 z-20 h-full bg-white/95" style={{ width: `${GUTTER_PX}px` }}>
              {/* 날짜 칸 (하루 한 칸) */}
              {dayList.map((d, dayIdx) => (
                <div
                  key={d.getTime()}
                  className={`absolute flex items-center justify-center overflow-hidden text-[10px] font-semibold ${dayIdx === todayDayIdx ? 'text-red-600' : 'text-slate-600'}`}
                  style={{ top: `${dayIdx * TIME_SLOTS.length * SLOT_PX}px`, height: `${TIME_SLOTS.length * SLOT_PX}px`, width: `${DATE_PX}px` }}
                >
                  {d.getMonth() + 1}/{d.getDate()}
                </div>
              ))}
              {/* 날짜 칸·복용 칸 사이 세로선 */}
              <div className="absolute top-0 bottom-0 w-px bg-slate-200" style={{ left: `${DATE_PX}px` }} />
              {/* 복용 칸 (아침·점심·저녁·자기전) */}
              {Array.from({ length: totalSlots }, (_, i) => {
                const slotIdx = i % TIME_SLOTS.length
                return (
                  <div
                    key={i}
                    className="absolute flex items-center justify-center overflow-hidden leading-none"
                    style={{ top: `${i * SLOT_PX}px`, height: `${SLOT_PX}px`, left: `${DATE_PX}px`, width: `${SLOTG_PX}px` }}
                  >
                    <span className={`${SLOT_TINT[slotIdx].text} text-[9px]`}>
                      {SLOT_PX >= 44 ? TIME_SLOTS[slotIdx] : TIME_SLOTS[slotIdx][0]}
                    </span>
                  </div>
                )
              })}
            </div>
            {/* 가로 격자선 (옅은 회색 실선. 칸은 slate-200, 날짜 변경은 slate-300) */}
            {Array.from({ length: totalSlots + 1 }, (_, i) => (
              <div
                key={i}
                className={`absolute inset-x-0 h-px ${i % TIME_SLOTS.length === 0 ? 'bg-slate-300' : 'bg-slate-200'}`}
                style={{ top: `${i * SLOT_PX}px` }}
              />
            ))}
            {/* 약 열 사이 세로선 */}
            {shownMeds.map(({ med }, colIdx) => (
              <div
                key={med.id}
                className="absolute top-0 bottom-0 w-px bg-slate-100"
                style={{ left: `${GUTTER_PX + colX[colIdx]}px` }}
              />
            ))}

            {/* 오늘선 (현재 시각 위치) */}
            {todayDayIdx >= 0 && todayDayIdx < totalDays && (
              <div
                className="absolute inset-x-0 z-10 h-[2px] bg-red-500"
                style={{ top: `${todayLineY}px` }}
                title="오늘"
              />
            )}

            {/* 각 약 열: 화면에 보이는 날에 든 약만 블록 표시 (인접한 칸은 합친다) */}
            {rowModels.map(({ med, name, tip, runs }, colIdx) => {
              // 범위 안에 블록이 없으면 열을 비워 둔다
              if (runs.length === 0) return null
              const daySlot = (d, s) => `${d.getMonth() + 1}/${d.getDate()} ${s}`
              return (
                <div
                  key={med.id}
                  className="absolute top-0 bottom-0"
                  style={{ left: `${GUTTER_PX + colX[colIdx]}px`, width: `${colW[colIdx]}px` }}
                  title={name}
                >
                  {runs.map((r) => {
                    const height = (r.endAbs - r.startAbs + 1) * SLOT_PX
                    const rangeTip = r.startAbs === r.endAbs
                      ? `${tip} · ${daySlot(r.startDay, r.startSlot)}`
                      : `${tip} · ${daySlot(r.startDay, r.startSlot)} ~ ${daySlot(r.endDay, r.endSlot)}`
                    return (
                      <div
                        key={r.startAbs}
                        className={`absolute flex items-center justify-center overflow-hidden rounded-lg border ${BLOCK.border} ${BLOCK.bg} shadow-sm`}
                        style={{ top: `${r.startAbs * SLOT_PX + 1}px`, height: `${Math.max(4, height - 2)}px`, left: '1px', right: '1px' }}
                        title={rangeTip}
                      >
                        {height - 2 >= 26 && (
                          <span className={`block max-w-full truncate px-1 text-center text-[10px] font-semibold ${BLOCK.text}`} title={name}>
                            {name}
                          </span>
                        )}
                      </div>
                    )
                  })}
                </div>
              )
            })}
            {/* 화면에 든 약이 하나도 없으면 격자만 둔다 (안내 문구 없음) */}
          </div>

        </div>
      </div>
    </div>
  )
}