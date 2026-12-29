import { useEffect, useState } from 'react'
import { createPortal } from 'react-dom'
import { useNavigate, useSearchParams } from 'react-router-dom'
import { useApi } from '../hooks/useApi.js'
import { CountSelect, PageNav } from '../components/common/PagingControls.jsx'
import { ErrorMessage, Loading } from '../components/common/Status.jsx'
import { HEALTH_INFO_CONSENT, addCareVisit, clearChatPhotoCache, addMedication, deleteCareVisit, deleteMedication, deleteMedicationDate, getConsent, listCareVisits, listDateMemos, listMedications, resolveHumanDrug, updateCareVisit, updateMedication, upsertDateMemo, withdrawAccount, withdrawConsent } from '../api'
import { TOKEN_KEY } from '../api/client.js'
import { clearComboList } from '../hooks/comboList.js'
import { clearEnvelopeAnalysis } from '../hooks/envelopeAnalysis.js'
import { clearPillAnalysis } from '../hooks/pillAnalysis.js'
import { ROUTES } from '../constants/routes.js'
import { SLOT_HOURS, TIME_SLOTS } from '../constants/drugs.js'
import { inputClass } from '../styles/classes.js'
import { useDialog } from '../components/envelope/dialog.jsx'
import HiraImport from './HiraImport.jsx'
import CautionSection from '../components/medication/CautionSection.jsx'
import MedCalendar from '../components/medication/MedCalendar.jsx'
import DrugDetailModal from '../components/drug/DrugDetailModal.jsx'

const DAY_MS = 86400000
const WEEKDAY = ['일', '월', '화', '수', '목', '금', '토']

// YYYYMMDD → Date. 대시·점·슬래시가 섞인 값도 받는다 (숫자以外 제거)
function parseDay(yyyymmdd) {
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

function todayMidnight() {
  const d = new Date()
  d.setHours(0, 0, 0, 0)
  return d
}

// 복용 칸별 은은한 색·그림
const SLOT_STYLE = {
  '아침': { pill: 'bg-amber-100 text-amber-800 border-amber-200', emoji: '🌅' },
  '점심': { pill: 'bg-sky-100 text-sky-800 border-sky-200', emoji: '🍱' },
  '저녁': { pill: 'bg-violet-100 text-violet-800 border-violet-200', emoji: '🌇' },
  '자기전': { pill: 'bg-indigo-100 text-indigo-800 border-indigo-200', emoji: '🌙' },
}

// 지금 시각 → 복용 칸. 식사 시간 ±30분 안이면 지금, 아니면 다음으로 오는 칸이다
function slotNow(date) {
  const mins = date.getHours() * 60 + date.getMinutes()
  const centerOf = (slot) => SLOT_HOURS[slot][0] * 60
  const gapOf = (slot) => {
    const diff = Math.abs(mins - centerOf(slot))
    return Math.min(diff, 1440 - diff)
  }
  for (const slot of TIME_SLOTS) {
    if (gapOf(slot) <= 30) return { slot, isNow: true }
  }
  // 오늘 남은 칸 중 가장 가까운 것, 없으면 내일 아침
  const later = TIME_SLOTS.filter((slot) => centerOf(slot) > mins)
  return { slot: later.length ? later[0] : '아침', isNow: false }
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

function slotsOf(m) {
  if (m.time_slots && m.time_slots.length > 0) {
    const slots = TIME_SLOTS.filter((s) => m.time_slots.includes(s))
    if (slots.length) return slots
  }
  return dosesToSlots(m.doses_daily)
}

// 오늘 먹는 약인지 (조제일자+복용일수로 판단, 날짜 없으면 먹는 중으로 본다)
function activeToday(m, today) {
  const start = parseDay(m.dispense_date)
  const total = parseInt(m.days_total, 10)
  if (!start || !(total >= 1 && total <= 3650)) return !start
  const end = new Date(start.getTime() + (total - 1) * DAY_MS)
  return start <= today && today <= end
}

// 지금 시간대 안내 말풍선. 약 이름은 늘어놓지 않고 '약정보' 버튼으로 목록의 그 약들로 보낸다
function TimeTip({ slot, isNow, count, onShow }) {
  const style = SLOT_STYLE[slot]
  const when = isNow ? '지금은' : '다음은'
  return (
    <div className="rounded-3xl border border-slate-200 bg-white p-4 shadow-sm">
      <div className="flex flex-wrap items-center gap-3">
        <span className="text-4xl" aria-hidden>{style.emoji}</span>
        <div className="min-w-0 flex-1">
          {count > 0 ? (
            <p className="text-lg font-bold text-slate-800">{when} {slot} 약이 있어요!</p>
          ) : (
            <>
              <p className="text-lg font-bold text-slate-800">{when} {slot} 시간!</p>
              <p className="mt-1 text-sm font-semibold text-slate-400">
                이 시간대 약은 없어요 🎉 푹 쉬어요!
              </p>
            </>
          )}
        </div>
        {count > 0 && (
          <button
            type="button"
            onClick={onShow}
            className={`rounded-2xl border px-4 py-2 text-sm font-bold shadow-sm hover:brightness-95 ${style.pill}`}
          >
            💊 약정보 ({count}개) →
          </button>
        )}
      </div>
    </div>
  )
}

// 날짜별 묶기. 같은 날 것은 붙어 나오고 최신 날짜가 먼저 나온다.
// 날짜 없으면 '직접 등록' 묶음으로 맨 앞에 둔다
function groupItems(list, getDate) {
  const pad2 = (n) => String(n).padStart(2, '0')
  const keyOf = (d) => `${d.getFullYear()}${pad2(d.getMonth() + 1)}${pad2(d.getDate())}`
  const byDate = new Map()
  const undated = []
  list.forEach((item) => {
    const d = parseDay(getDate(item))
    if (!d) { undated.push(item); return }
    const key = keyOf(d)
    if (!byDate.has(key)) byDate.set(key, [])
    byDate.get(key).push(item)
  })
  // YYYYMMDD 문자열이라 사전식 정렬이 날짜 순서와 같다
  const dates = [...byDate.keys()].sort((a, b) => (a < b ? 1 : -1))
  const groups = dates.map((key) => ({ key, items: byDate.get(key) }))
  if (undated.length) groups.unshift({ key: 'direct', items: undated })
  return groups
}

// 기간 글자 (예: 12/15~12/17). 해를 넘기면 연도까지 적는다 (예: 25.12/30~26.1/5)
function periodText(start, end) {
  if (start.getFullYear() !== end.getFullYear()) {
    const y = (d) => `${String(d.getFullYear()).slice(2)}.${d.getMonth() + 1}/${d.getDate()}`
    return `${y(start)}~${y(end)}`
  }
  return `${start.getMonth() + 1}/${start.getDate()}~${end.getMonth() + 1}/${end.getDate()}`
}

// 약 하나의 복용기간 (조제일부터 복용일수만큼). 날짜·일수가 없으면 null
function medPeriodLabel(m) {
  const start = parseDay(m.dispense_date)
  const total = parseInt(m.days_total, 10)
  if (!start || !(total >= 1 && total <= 3650)) return null
  return periodText(start, new Date(start.getTime() + (total - 1) * DAY_MS))
}

// 날짜 쪽지 라벨. 여러 해가 섞이면 연도까지 적는다
function dateLabel(key, multiYear) {
  if (key === 'direct') return null
  const week = WEEKDAY[new Date(+key.slice(0, 4), +key.slice(4, 6) - 1, +key.slice(6, 8)).getDay()]
  const md = `${+key.slice(4, 6)}/${+key.slice(6, 8)}`
  return multiYear ? `${key.slice(2, 4)}년 ${md} ${week}` : `${md} ${week}`
}

export default function Medications() {
  const meds = useApi(listMedications)
  const visits = useApi(listCareVisits)
  // 처방일자는 기본 오늘, 복용일수는 기본 30일
  const todayStr = () => {
    const t = new Date()
    const p = (n) => String(n).padStart(2, '0')
    return `${t.getFullYear()}-${p(t.getMonth() + 1)}-${p(t.getDate())}`
  }
  const [settingsOpen, setSettingsOpen] = useState(true)
  const [addOpen, setAddOpen] = useState(false)
  const [sharedDate, setSharedDate] = useState(todayStr())
  // 채팅 등 다른 화면에서 ?import=1로 오면 가져오기 패널을 펼친 채 시작한다
  const [searchParams] = useSearchParams()
  const [importOpen, setImportOpen] = useState(searchParams.get('import') === '1')
  const [deleteMode, setDeleteMode] = useState(false)
  const [ask, dialog] = useDialog()
  const navigate = useNavigate()
  const [consentAgreed, setConsentAgreed] = useState(null)
  const [dangerOpen, setDangerOpen] = useState(false)
  // 좁은 화면(xl 미만): 설정은 아래 시트로, 달력은 맨 위에 접어 둔다
  const [sheetOpen, setSheetOpen] = useState(false)
  const wideScreen = typeof window !== 'undefined' && window.matchMedia('(min-width: 1280px)').matches
  useEffect(() => {
    if (!sheetOpen) return
    const onKey = (e) => e.key === 'Escape' && setSheetOpen(false)
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [sheetOpen])
  const [withdrawBusy, setWithdrawBusy] = useState(false)
  const [withdrawMsg, setWithdrawMsg] = useState('')
  const [leaveBusy, setLeaveBusy] = useState(false)
  const [leaveMsg, setLeaveMsg] = useState('')
  useEffect(() => {
    getConsent(HEALTH_INFO_CONSENT).then((c) => setConsentAgreed(c.agreed)).catch(() => setConsentAgreed(null))
  }, [])
  async function askWithdraw() {
    setWithdrawMsg('')
    const picked = await ask(
      '민감정보 동의를 철회하면 저장된 진료·투약 정보와 채팅에 올린 사진이 모두 지워지고 복구할 수 없어요. 정말 철회할까요?',
      [
        { label: '취소', tone: 'plain', value: false },
        { label: '철회하기', tone: 'danger', value: true },
      ],
    )
    if (!picked) return
    setWithdrawBusy(true)
    try {
      await withdrawConsent(HEALTH_INFO_CONSENT)
      clearChatPhotoCache() // 서버에서 지운 채팅 사진이 메모리에 남아 보이지 않게
      setConsentAgreed(false)
      setWithdrawMsg('동의를 철회했고 저장된 진료·투약 정보와 채팅 사진을 지웠어요.')
      meds.reload()
      visits.reload()
      memos.reload()
    } catch (e) {
      setWithdrawMsg(e.message ?? '철회에 실패했어요. 다시 시도해 주세요.')
    } finally {
      setWithdrawBusy(false)
    }
  }
  async function askLeave() {
    setLeaveMsg('')
    const picked = await ask(
      '탈퇴하면 계정과 저장된 모든 정보(복약·진찰·메모·동의·대화)가 모두 지워지고 복구할 수 없어요. 정말 탈퇴할까요?',
      [
        { label: '취소', tone: 'plain', value: false },
        { label: '탈퇴하기', tone: 'danger', value: true },
      ],
    )
    if (!picked) return
    setLeaveBusy(true)
    try {
      await withdrawAccount()
      // 서버에서 세션까지 폐기했으니 토큰만 버리고 로그인 화면으로 (서버 로그아웃 호출은 401 자동 이동과 겹쳐서 안 함)
      localStorage.removeItem(TOKEN_KEY)
      clearEnvelopeAnalysis()
      clearPillAnalysis()
      clearComboList()
      clearChatPhotoCache()
      navigate(ROUTES.login)
    } catch (e) {
      setLeaveMsg(e.message ?? '탈퇴에 실패했어요. 다시 시도해 주세요.')
      setLeaveBusy(false)
    }
  }
  // 세로 목록 쪽 나누기. 한 쪽 날짜 카드 수 1·3·5·10개 중 고름
  const [page, setPage] = useState(1)
  const [perPage, setPerPage] = useState(3)
  const items = meds.data?.items ?? []
  const visitItems = visits.data?.items ?? []
  const memos = useApi(listDateMemos)
  const memoByDate = Object.fromEntries((memos.data?.items ?? []).map((m) => [m.memo_date, m.text]))
  const medGroups = groupItems(items, (m) => m.dispense_date)
  const visitGroups = groupItems(visitItems, (v) => v.visit_date)
  // 여러 해가 섞이면 연도까지 적는다 (약·진찰 합쳐서 판단)
  const multiYear = new Set(
    [...medGroups, ...visitGroups].flatMap((g) => (g.key === 'direct' ? [] : [g.key.slice(0, 4)])),
  ).size > 1
  // 날짜 하나로 묶기: 약 묶음과 진찰 묶음을 같은 날짜끼리 합친다 (직접 등록 먼저, 최신 먼저)
  const dateCards = (() => {
    const byKey = new Map()
    medGroups.forEach((g) => byKey.set(g.key, { meds: g.items, visits: [] }))
    visitGroups.forEach((g) => {
      if (!byKey.has(g.key)) byKey.set(g.key, { meds: [], visits: [] })
      byKey.get(g.key).visits = g.items
    })
    const keys = [...byKey.keys()].sort((a, b) =>
      a === 'direct' ? -1 : b === 'direct' ? 1 : a < b ? 1 : -1,
    )
    return keys.map((key) => ({ key, ...byKey.get(key) }))
  })()
  // 쪽 나누기. 데이터가 줄면 쪽 번호는 마지막 쪽으로 당긴다
  const totalPages = Math.max(1, Math.ceil(dateCards.length / perPage))
  const safePage = Math.min(Math.max(page, 1), totalPages)
  const pageCards = dateCards.slice((safePage - 1) * perPage, safePage * perPage)

  function choosePerPage(n) {
    setPerPage(n)
    setPage(1)
  }

  function goPage(p) {
    setPage(Math.min(Math.max(p, 1), totalPages))
  }

  // 달력 표시: 약 받은 날(조제일자)·진찰한 날 개수, 복용 중인 날(조제일부터 복용일수 동안)
  const calendarMarks = {}
  medGroups.forEach((g) => {
    if (g.key !== 'direct') calendarMarks[g.key] = { meds: g.items.length, visits: 0 }
  })
  visitGroups.forEach((g) => {
    if (g.key === 'direct') return
    calendarMarks[g.key] = { meds: calendarMarks[g.key]?.meds ?? 0, visits: g.items.length }
  })
  const takingDays = new Set()
  items.forEach((m) => {
    const s = parseDay(m.dispense_date)
    const total = parseInt(m.days_total, 10)
    if (!s || !(total >= 1 && total <= 3650)) return
    // 한 약이 너무 길게 칠하지 않도록 1년까지만
    for (let i = 0; i < Math.min(total, 366); i++) {
      const d = new Date(s.getFullYear(), s.getMonth(), s.getDate() + i)
      takingDays.add(`${d.getFullYear()}${String(d.getMonth() + 1).padStart(2, '0')}${String(d.getDate()).padStart(2, '0')}`)
    }
  })
  const latestKey = dateCards.find((c) => c.key !== 'direct')?.key ?? null

  // 지금(또는 다음) 복용 칸에 먹을 오늘 약. 안내 카드의 '약정보'가 이 약들로 보낸다
  const { slot: tipSlot, isNow: tipIsNow } = slotNow(new Date())
  const today = todayMidnight()
  const slotMedIds = new Set(
    items.filter((m) => activeToday(m, today) && slotsOf(m).includes(tipSlot)).map((m) => m.id),
  )
  // 그 약이 든 날짜 카드들 (목록 순서). 여러 장이면 누를 때마다 다음 카드로
  const slotCardKeys = dateCards.filter((c) => c.meds.some((m) => slotMedIds.has(m.id))).map((c) => c.key)
  const [slotCursor, setSlotCursor] = useState(0)
  const [highlightIds, setHighlightIds] = useState(null)

  // 달력에서 날짜를 누르면 그 카드가 있는 쪽으로 넘기고, 그려진 뒤 카드로 스크롤한다
  const [jump, setJump] = useState(null)
  const [flashKey, setFlashKey] = useState(null)
  function pickDate(key, meds = null) {
    const idx = dateCards.findIndex((c) => c.key === key)
    if (idx < 0) return
    setPage(Math.floor(idx / perPage) + 1)
    setJump({ key, meds, at: Date.now() })
  }
  // 안내 카드 '약정보': 지금 시간대 약이 있는 카드로 가서 그 약들만 칠한다
  function showSlotMeds() {
    if (!slotCardKeys.length) return
    const i = slotCursor % slotCardKeys.length
    setSlotCursor(i + 1)
    pickDate(slotCardKeys[i], slotMedIds)
  }
  useEffect(() => {
    if (!jump) return
    const el = document.getElementById(`date-card-${jump.key}`)
    if (!el) return
    el.scrollIntoView({ behavior: 'smooth', block: 'start' })
    setFlashKey(jump.key)
    setHighlightIds(jump.meds)
    const t1 = setTimeout(() => setFlashKey(null), 1600)
    const t2 = setTimeout(() => setHighlightIds(null), 2600)
    return () => { clearTimeout(t1); clearTimeout(t2) }
  }, [jump])

  // 설정 내용: 넓은 화면은 왼쪽 카드, 휴대폰·좁은 화면은 ⚙ 버튼으로 여는 아래 시트에 같은 것을 넣는다
  const settingsBody = (
    <>
              <CountSelect perPage={perPage} onPerPage={choosePerPage} split label="한쪽에 볼 카드 수" />
              <button
                type="button"
                onClick={() => setDangerOpen((o) => !o)}
                aria-expanded={dangerOpen}
                aria-label={dangerOpen ? '위험 구역 접기' : '위험 구역 펴기'}
                className="mt-2 flex w-full items-center gap-1 border-t border-slate-100 pt-2 text-red-500 hover:text-red-700"
              >
                <span className="flex-1 text-left text-sm font-bold">위험 구역</span>
                <svg viewBox="0 0 12 12" aria-hidden
                  className={`h-3 w-3 shrink-0 origin-center transition-transform duration-300 ${dangerOpen ? '' : 'rotate-180'}`}>
                  <path d="M2 7.5 6 3.5 10 7.5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                </svg>
              </button>
              {dangerOpen && (
                <div className="mt-1 rounded-2xl border border-red-200 bg-red-50 p-2">
                  <p className="text-sm font-bold text-slate-700">민감정보(건강정보) 동의</p>
                  <p className="mt-1 text-xs text-slate-500">
                    {consentAgreed == null
                      ? '동의 상태를 불러오는 중이에요.'
                      : consentAgreed
                        ? '지금 동의 중이에요. 철회하면 저장된 진료·투약 정보와 채팅에 올린 사진이 모두 지워지고 복구할 수 없어요.'
                        : '지금은 동의하지 않았어요.'}
                  </p>
                  <button
                    type="button"
                    onClick={askWithdraw}
                    disabled={withdrawBusy || consentAgreed === false}
                    className="mt-2 w-full rounded-2xl bg-white px-4 py-2 text-sm font-bold text-red-600 shadow-sm ring-1 ring-slate-200 hover:bg-red-50 disabled:opacity-40"
                  >
                    {withdrawBusy ? '철회하는 중…' : '동의 철회하기'}
                  </button>
                  {withdrawMsg && <p className="mt-1 text-xs font-semibold text-slate-600">{withdrawMsg}</p>}
                  <p className="mt-2 border-t border-red-200 pt-2 text-sm font-bold text-slate-700">회원탈퇴</p>
                  <p className="mt-1 text-xs text-slate-500">
                    탈퇴하면 계정과 저장된 모든 정보(복약·진찰·메모·동의·대화)가 모두 지워지고 복구할 수 없어요.
                  </p>
                  <button
                    type="button"
                    onClick={askLeave}
                    disabled={leaveBusy}
                    className="mt-2 w-full rounded-2xl bg-red-600 px-4 py-2 text-sm font-bold text-white shadow-sm hover:bg-red-500 disabled:opacity-40"
                  >
                    {leaveBusy ? '탈퇴하는 중…' : '회원탈퇴'}
                  </button>
                  {leaveMsg && <p className="mt-1 text-xs font-semibold text-slate-600">{leaveMsg}</p>}
                </div>
              )}
              <CautionSection meds={meds.data} />
    </>
  )

  return (
    <div className="relative left-1/2 w-screen -translate-x-1/2">
      {/* 좁은 화면 설정 시트: 아래에서 올라오고 뒤는 어두워짐 (아래 탭보다 위).
          이 화면 바깥 틀이 translate로 화면 폭을 넓혀 fixed가 그 틀에 묶이므로 body로 빼서 그린다 */}
      {createPortal(
        <>
          <div
            onClick={() => setSheetOpen(false)}
            aria-hidden="true"
            className={`fixed inset-0 z-[60] bg-slate-900/40 transition-opacity duration-300 xl:hidden ${sheetOpen ? 'opacity-100' : 'pointer-events-none opacity-0'}`}
          />
          <div
            role="dialog"
            aria-label="설정"
            aria-hidden={!sheetOpen}
            inert={!sheetOpen}
            className={`fixed inset-x-0 bottom-0 z-[70] max-h-[85dvh] overflow-y-auto rounded-t-3xl bg-white px-4 pt-3 pb-[calc(1rem+env(safe-area-inset-bottom))] shadow-2xl transition-transform duration-300 ease-out motion-reduce:transition-none xl:hidden ${sheetOpen ? 'translate-y-0' : 'translate-y-full'}`}
          >
            <div className="mx-auto mb-2 h-1 w-10 rounded-full bg-slate-200" />
            <div className="mb-2 flex items-center">
              <span className="flex-1 text-sm font-bold text-slate-700">⚙ 설정</span>
              <button type="button" onClick={() => setSheetOpen(false)} aria-label="설정 닫기" className="rounded-lg px-2 py-1 text-slate-500 hover:bg-slate-100">✕</button>
            </div>
            {settingsBody}
          </div>
        </>,
        document.body,
      )}
      <div className="mx-auto flex max-w-[1600px] flex-col gap-3 px-3 xl:flex-row xl:items-start xl:justify-between">
      {/* 설정: 왼쪽 격리 배치 (달력과 마주 본다). 달력과 같은 카드 모양. 흐름에 붙어 스크롤해도 어긋나지 않는다 */}
      <aside className="hidden shrink-0 xl:order-1 xl:sticky xl:top-28 xl:block xl:w-60">
        <div className="w-full rounded-3xl border border-slate-200 bg-white p-4 shadow-sm xl:w-60">
          <button
            type="button"
            onClick={() => setSettingsOpen((o) => !o)}
            aria-expanded={settingsOpen}
            aria-label={settingsOpen ? '설정 접기' : '설정 펴기'}
            className="flex w-full items-center gap-1 text-slate-500 hover:text-slate-800"
          >
            <span className="px-1 text-sm" aria-hidden>⚙</span>
            <span className="flex-1 text-center text-sm font-bold">설정</span>
            <svg viewBox="0 0 12 12" aria-hidden
              className={`mx-1 h-3 w-3 shrink-0 origin-center transition-transform duration-300 ${settingsOpen ? '' : 'rotate-180'}`}>
              <path d="M2 7.5 6 3.5 10 7.5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
            </svg>
          </button>
          {settingsOpen && (
            <div className="mt-1.5 border-t border-slate-100 pt-2">
              {settingsBody}
            </div>
          )}
        </div>
      </aside>
      {/* 달력: 오른쪽 격리 배치. 설정과 같은 카드 모양. 흐름에 붙어 스크롤해도 어긋나지 않는다 */}
      {!meds.loading && !visits.loading && !meds.error && !visits.error ? (
        <aside className="order-1 shrink-0 xl:order-3 xl:sticky xl:top-28 xl:w-60">
          <MedCalendar marks={calendarMarks} takingDays={takingDays} initialKey={latestKey}
            selectedKey={jump?.key} onPick={pickDate} defaultOpen={wideScreen} />
        </aside>
      ) : (
        <aside className="order-1 shrink-0 xl:order-3 xl:sticky xl:top-28 xl:w-60">
          <div className="flex w-full items-center justify-center rounded-3xl border border-slate-200 bg-white p-4 shadow-sm xl:w-60">
            <p className="text-xs font-semibold text-slate-400">달력을 불러오는 중이에요.</p>
          </div>
        </aside>
      )}

      <div className="order-2 min-w-0 flex-1 space-y-5 xl:order-2 xl:max-w-4xl">
      {meds.loading || visits.loading ? <Loading /> : (
        <TimeTip slot={tipSlot} isNow={tipIsNow} count={slotMedIds.size} onShow={showSlotMeds} />
      )}

      <div className={`flex flex-wrap items-center justify-center gap-2 transition-[margin-bottom] duration-300 ease-out ${addOpen || importOpen ? '' : '-mb-3'}`}>
        <button
          type="button"
          onClick={() => setAddOpen((o) => !o)}
          aria-expanded={addOpen}
          className="rounded-2xl bg-white px-4 py-2 text-sm font-bold text-slate-700 shadow-sm ring-1 ring-slate-200 hover:bg-slate-50"
        >
          {addOpen ? '✖ 닫기' : '＋ 기록 추가'}
        </button>
        <button
          type="button"
          onClick={() => setImportOpen((o) => !o)}
          aria-expanded={importOpen}
          className="rounded-2xl bg-white px-4 py-2 text-sm font-bold text-slate-700 shadow-sm ring-1 ring-slate-200 hover:bg-slate-50"
        >
          {importOpen ? '✖ 닫기' : '📥 가져오기'}
        </button>
        <button
          type="button"
          onClick={() => setDeleteMode((o) => !o)}
          aria-pressed={deleteMode}
          className={`rounded-2xl px-4 py-2 text-sm font-bold shadow-sm ring-1 ring-slate-200 hover:bg-slate-50 ${deleteMode ? 'bg-red-500 text-white hover:bg-red-400' : 'bg-white text-slate-700'}`}
        >
          🗑 삭제
        </button>
        <button
          type="button"
          onClick={() => setSheetOpen(true)}
          aria-label="설정 열기"
          className="rounded-2xl bg-white px-4 py-2 text-sm font-bold text-slate-700 shadow-sm ring-1 ring-slate-200 hover:bg-slate-50 xl:hidden"
        >
          ⚙ 설정
        </button>
      </div>

      {/* 기록 추가 (약·진찰). 버튼을 누르면 펼쳐진다 */}
      <div className={`grid transition-[grid-template-rows] duration-300 ease-out ${addOpen ? 'grid-rows-[1fr]' : 'grid-rows-[0fr]'}`}>
        <div className="overflow-hidden">
          <div className="space-y-3 rounded-3xl border border-slate-200 bg-white p-4 shadow-sm">
            <label className="block text-xs font-semibold text-slate-500">날짜 (약·진찰 공통)
              <input type="date" className={`${inputClass} mt-0.5 w-full`} value={sharedDate}
                onChange={(e) => setSharedDate(e.target.value)} />
            </label>
            <div className="grid items-start gap-3 md:grid-cols-2">
              <div className="space-y-3">
                <p className="text-xs font-bold text-slate-400">💊 약 등록</p>
                <MedAddForm date={sharedDate} onDone={() => setAddOpen(false)} onChanged={meds.reload} />
              </div>
              <div className="space-y-3">
                <p className="text-xs font-bold text-slate-400">🩺 진찰기록</p>
                <VisitAddForm date={sharedDate} onDone={() => setAddOpen(false)} onChanged={() => { meds.reload(); visits.reload(); memos.reload() }} />
              </div>
            </div>
          </div>
        </div>
      </div>
      {/* 가져오기 (심평원 PDF). 펼치면 같은 페이지 안에서 바로 불러온다 */}
      <div className={`grid transition-[grid-template-rows] duration-300 ease-out ${importOpen ? 'grid-rows-[1fr]' : 'grid-rows-[0fr]'}`}>
        <div className="overflow-hidden">
          <HiraImport onImported={() => { meds.reload(); visits.reload(); memos.reload() }} />
        </div>
      </div>
      <ErrorMessage error={meds.error || visits.error || memos.error} />

      {/* 날짜 카드 목록: 세로 쌓기 + 쪽 나누기. 날짜 하나로 묶고, 안에 왼쪽 약·오른쪽 진찰기록으로 나눈다 */}
      {!meds.loading && !visits.loading && !meds.error && !visits.error && dateCards.length > 0 && (
        <div className="space-y-3">
          <div className="flex justify-center">
            <PageNav page={safePage} totalPages={totalPages} onPage={goPage} />
          </div>
          {pageCards.map((card) => (
            <DateCard
              key={card.key}
              label={card.key === 'direct' ? null : dateLabel(card.key, multiYear)}
              meds={card.meds}
              visits={card.visits}
              memo={card.key === 'direct' ? null : (memoByDate[card.key] ?? null)}
              dateKey={card.key === 'direct' ? null : card.key}
              onMedsChanged={meds.reload}
              onMemoChanged={memos.reload}
              onDateChanged={() => { meds.reload(); visits.reload(); memos.reload() }}
              deleteMode={deleteMode}
              flash={flashKey === card.key}
              highlightIds={highlightIds}
              cardId={`date-card-${card.key}`}
            />
          ))}
          <div className="flex justify-center">
            <PageNav page={safePage} totalPages={totalPages} onPage={goPage} />
          </div>
        </div>
      )}

      {dateCards.length === 0 && !meds.loading && !visits.loading && !meds.error && !visits.error && (
        <div className="rounded-3xl border border-dashed border-slate-300 bg-white p-8 text-center shadow-sm">
          <p className="mt-2 text-base font-bold text-slate-700">아직 등록된 약이 없어요!</p>
          <p className="mt-1 text-sm font-semibold text-slate-400">위 버튼으로 직접 등록하거나 가져오기에서 불러오세요.</p>
        </div>
      )}

      </div>
      {dialog}
      </div>
    </div>
  )
}

// 날짜 카드 한 장. 왼쪽에 복용약 박스, 오른쪽에 진찰기록 박스를 묶는다.
// 한쪽만 있으면 있는 쪽만 넓게 쓴다
// 날짜 메모 한 칸 (카드 맨 위). 없으면 연한 추가 버튼만 보인다
function DateMemoBox({ memo, dateKey, onChanged }) {
  const [editing, setEditing] = useState(false)
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState(null)
  if (!dateKey) return null

  function open() {
    setText(memo || '')
    setError(null)
    setEditing(true)
  }

  async function save() {
    setBusy(true)
    setError(null)
    try {
      await upsertDateMemo(dateKey, text)
      setEditing(false)
      onChanged()
    } catch (err) {
      setError(err)
    } finally {
      setBusy(false)
    }
  }

  if (!editing) {
    if (!memo) {
      return (
        <button
          type="button" onClick={open}
          className="w-full rounded-xl border border-dashed border-slate-300 px-2 py-1.5 text-xs font-bold text-slate-400 hover:bg-slate-50"
        >
          ＋ 메모
        </button>
      )
    }
    return (
      <div className="rounded-xl border border-yellow-200 bg-yellow-50 px-2.5 py-2">
        <div className="flex items-start gap-1">
          <p className="min-w-0 flex-1 whitespace-pre-wrap text-xs font-semibold text-slate-700">📝 {memo}</p>
          <button
            type="button" title="메모 고치기" aria-label="메모 고치기" onClick={open}
            className="rounded px-0.5 text-xs text-slate-400 hover:bg-yellow-200"
          >
            ✏️
          </button>
        </div>
      </div>
    )
  }
  return (
    <div className="space-y-1.5 rounded-xl border border-yellow-200 bg-yellow-50 p-2">
      <textarea
        rows={2} maxLength={500} placeholder="이 날짜 메모" value={text}
        onChange={(e) => setText(e.target.value)}
        className={`${inputClass} w-full text-xs`} autoFocus
      />
      {error && <p className="text-xs font-bold text-red-500">{error.message}</p>}
      <div className="flex gap-1.5">
        <button type="button" disabled={busy} onClick={save}
          className="flex-1 rounded-lg bg-amber-400 px-2 py-1 text-xs font-bold text-white hover:bg-amber-300 disabled:opacity-50">
          저장!
        </button>
        <button type="button" onClick={() => setEditing(false)}
          className="rounded-lg bg-slate-200 px-2 py-1 text-xs font-bold text-slate-600 hover:bg-slate-300">
          취소
        </button>
      </div>
      {memo && <p className="text-[11px] font-semibold text-slate-400">다 지우고 저장하면 메모가 사라져요.</p>}
    </div>
  )
}

function DateCard({ label, meds, visits, memo, dateKey, onMedsChanged, onMemoChanged, onDateChanged, deleteMode, flash, highlightIds, cardId }) {
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState(null)
  async function removeDate() {
    setBusy(true)
    setError(null)
    try {
      await deleteMedicationDate(dateKey)
      setConfirming(false)
      onDateChanged()
    } catch (err) {
      setError(err)
      setConfirming(false)
    } finally {
      setBusy(false)
    }
  }
  const parts = [`약 ${meds.length}개`, `진찰 ${visits.length}개`]
  if (memo) parts.push('메모')
  return (
    <article id={cardId}
      className={`scroll-mt-28 space-y-2 rounded-3xl border bg-white p-3 shadow-sm transition-shadow duration-500 ${flash ? 'border-emerald-400 ring-4 ring-emerald-300' : 'border-slate-200'}`}>
      {deleteMode && dateKey && (
        <div className="flex justify-center">
          <button
            type="button" title="이날 기록 지우기" aria-label="이날 기록 지우기"
            onClick={() => { setConfirming((c) => !c); setError(null) }}
            className="rounded-lg p-1 hover:bg-red-50"
          >
            <svg width="15" height="15" viewBox="0 0 24 24" fill="#ffffff" stroke="#64748b" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
              <path d="M3 6h18" />
              <path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2m3 0v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6" />
            </svg>
          </button>
        </div>
      )}
      {confirming && (
        <div className="flex items-center gap-2 rounded-xl bg-red-50 p-1.5 text-xs font-bold">
          <span className="flex-1 text-slate-600">{parts.join('·')} 지울까요?</span>
          <button type="button" disabled={busy} onClick={removeDate}
            className="rounded-lg bg-red-500 px-2 py-1 text-white hover:bg-red-400 disabled:opacity-50">
            지우기
          </button>
          <button type="button" onClick={() => setConfirming(false)}
            className="rounded-lg bg-slate-200 px-2 py-1 text-slate-600 hover:bg-slate-300">
            취소
          </button>
        </div>
      )}
      {error && <p className="text-xs font-bold text-red-500">삭제 실패: {error.message}</p>}
      <p className="text-center text-base font-bold text-slate-800">
          {label ?? '📥 직접 등록'}
      </p>
      <DateMemoBox memo={memo} dateKey={dateKey} onChanged={onMemoChanged} />
      <div className="grid grid-cols-1 items-start gap-2 sm:grid-cols-2">
        <div className="space-y-2">
          <p className="text-xs font-bold text-slate-400">💊 처방약</p>
          {meds.length > 0 ? (
            meds.map((m) => (
              <MedBox key={m.id} med={m} onChanged={onMedsChanged} highlight={!!highlightIds?.has(m.id)} />
            ))
          ) : (
            <p className="rounded-2xl border border-dashed border-slate-300 px-2.5 py-4 text-center text-xs font-bold text-slate-400">
              복용약이 없어요
            </p>
          )}
        </div>
        <div className="space-y-2">
          <p className="text-xs font-bold text-slate-400">🩺 진찰기록</p>
          {visits.length > 0 ? (
            visits.map((v) => (
              <VisitBox key={v.id} visit={v} onChanged={onDateChanged} />
            ))
          ) : (
            <p className="rounded-2xl border border-dashed border-slate-300 px-2.5 py-4 text-center text-xs font-bold text-slate-400">
              진찰기록이 없어요
            </p>
          )}
        </div>
      </div>
    </article>
  )
}

// 약 박스 한 장 (연필·지우개 버튼 포함)
function MedBox({ med, onChanged, highlight = false }) {
  const [editing, setEditing] = useState(false)
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState(null)
  if (editing) {
    return <MedEditForm med={med} onDone={() => setEditing(false)} onChanged={onChanged} />
  }
  const name = med.product_name || med.drug_name
  const sub = [med.prescriber, med.dispenser].filter(Boolean).join('→')
  const total = parseInt(med.days_total, 10)
  const days = total >= 1 && total <= 3650 ? `${total}일분` : null
  const period = medPeriodLabel(med)

  async function remove() {
    setBusy(true)
    setError(null)
    try {
      await deleteMedication(med.id)
      setConfirming(false)
      onChanged()
    } catch (err) {
      setError(err)
      setConfirming(false)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className={`flex overflow-hidden rounded-2xl border bg-amber-50 transition-shadow duration-500 ${highlight ? 'border-emerald-400 ring-4 ring-emerald-300' : 'border-amber-200'}`}>
      <div className="min-w-0 flex-1 p-2.5">
      <MedNameLink med={med} name={name} />
      <div className="mt-1.5 flex flex-wrap gap-1">
        {slotsOf(med).map((slot) => (
          <span key={slot} className={`rounded-full border px-1.5 py-px text-[11px] font-bold ${SLOT_STYLE[slot].pill}`}>
            {SLOT_STYLE[slot].emoji} {slot}
          </span>
        ))}
        {days && (
          <span className="rounded-full border border-slate-200 bg-white px-1.5 py-px text-[11px] font-bold text-slate-500">
            📅 {period ? `${period} (${days})` : days}
          </span>
        )}
      </div>
      {sub && <p className="mt-1 truncate text-xs font-semibold text-slate-500" title={sub}>{sub}</p>}
      {confirming && (
        <div className="mt-2 flex items-center gap-2 rounded-xl bg-white/70 p-1.5 text-xs font-bold">
          <span className="flex-1 text-slate-600">정말 지울까요?</span>
          <button type="button" disabled={busy} onClick={remove}
            className="rounded-lg bg-red-500 px-2 py-1 text-white hover:bg-red-400 disabled:opacity-50">
            지우기
          </button>
          <button type="button" onClick={() => setConfirming(false)}
            className="rounded-lg bg-slate-200 px-2 py-1 text-slate-600 hover:bg-slate-300">
            취소
          </button>
        </div>
      )}
      {error && <p className="mt-1 text-xs font-bold text-red-500">저장 실패: {error.message}</p>}
      </div>
      <div className="mr-1 flex flex-col" role="group" aria-label={`${name} 편집`}>
        <button
          type="button" title="고치기" aria-label={`${name} 고치기`}
          onClick={() => { setEditing(true); setConfirming(false); setError(null) }}
          className="flex flex-1 items-center rounded-tr-xl px-1.5 hover:bg-amber-100"
        >
          <svg width="15" height="15" viewBox="0 0 24 24" fill="#ffffff" stroke="#64748b" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
            <path d="M17 3a2.8 2.8 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z" />
          </svg>
        </button>
        <div className="h-[2px] rounded-full bg-white outline outline-1 outline-slate-200" aria-hidden />
        <button
          type="button" title="지우기" aria-label={`${name} 지우기`}
          onClick={() => { setConfirming((c) => !c); setError(null) }}
          className="flex flex-1 items-center rounded-br-xl px-1.5 hover:bg-amber-100"
        >
          <svg width="15" height="15" viewBox="0 0 24 24" fill="#ffffff" stroke="#64748b" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
            <path d="M3 6h18" />
            <path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2m3 0v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6" />
          </svg>
        </button>
      </div>
    </div>
  )
}

// 약 이름: 누르면 약 상세 정보를 가운데 창(팝업)으로 띄운다 (사용자 결정). 약 번호(drug_id)가 있으면 바로,
// 없으면 서버가 우리 약 데이터 → 공공 API(찾으면 저장) 순서로 번호를 찾는다
function MedNameLink({ med, name }) {
  const [openId, setOpenId] = useState(null)
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState(null)

  async function open() {
    if (busy) return
    if (med.drug_id != null) {
      setOpenId(med.drug_id)
      return
    }
    setBusy(true)
    setNotice(null)
    try {
      const res = await resolveHumanDrug(name)
      if (res.id != null) setOpenId(res.id)
      else setNotice('약 정보를 찾지 못했어요.')
    } catch (err) {
      setNotice(`약 정보를 불러오지 못했어요: ${err.message}`)
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <button
        type="button"
        onClick={open}
        disabled={busy}
        title={`${name} 상세 정보 보기`}
        className="block w-full truncate text-left text-sm font-bold text-slate-800 hover:text-emerald-700 hover:underline disabled:cursor-wait"
      >
        {name}
      </button>
      {busy && <p className="mt-0.5 text-[11px] font-bold text-emerald-600">약 정보를 찾는 중…</p>}
      {notice && <p className="mt-0.5 text-[11px] font-bold text-slate-500">{notice}</p>}
      {openId != null && <DrugDetailModal id={openId} onClose={() => setOpenId(null)} />}
    </>
  )
}

// 약 고치기 폼 (박스 자리에서 펼쳐진다)
function MedEditForm({ med, onDone, onChanged }) {
  const toInputDate = (yyyymmdd) => {
    const d = parseDay(yyyymmdd)
    if (!d) return ''
    const p = (n) => String(n).padStart(2, '0')
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
  }
  const [name, setName] = useState(med.product_name || med.drug_name || '')
  const [slots, setSlots] = useState(slotsOf(med))
  const [date, setDate] = useState(toInputDate(med.dispense_date))
  const [days, setDays] = useState(med.days_total || '')
  const [error, setError] = useState(null)
  const [busy, setBusy] = useState(false)
  // 카탈로그에서 온 약은 이름이 DB를 따라가니 이름만 잠근다
  const nameLocked = med.drug_id != null

  function toggleSlot(slot) {
    setSlots((s) => (s.includes(slot) ? s.filter((x) => x !== slot) : [...s, slot]))
  }

  async function submit(e) {
    e.preventDefault()
    setError(null)
    if (!slots.length) {
      setError(new Error('복용 시간대를 하나 이상 고르세요.'))
      return
    }
    if (!name.trim()) {
      setError(new Error('약 이름을 입력하세요.'))
      return
    }
    setBusy(true)
    try {
      await updateMedication(med.id, {
        drug_id: med.drug_id,
        product_name: name.trim(),
        time_slots: slots,
        // 약별 메모는 화면에서 받지 않아 기존 값을 그대로 둔다
        memo: med.memo,
        dispense_date: (date || '').replaceAll('-', ''),
        days_total: (days || '').trim(),
      })
      onChanged()
      onDone()
    } catch (err) {
      setError(err)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form onSubmit={submit} className="space-y-1.5 rounded-2xl border border-emerald-200 bg-emerald-50 p-2.5">
      <input className={`${inputClass} w-full text-sm`} placeholder="약 이름" value={name}
        disabled={nameLocked} title={nameLocked ? '카탈로그 약은 이름이 DB를 따라갑니다' : undefined}
        onChange={(e) => setName(e.target.value)} />
      <div className="flex flex-wrap gap-1 text-[11px] font-bold">
        {TIME_SLOTS.map((slot) => (
          <label key={slot} className={`flex cursor-pointer items-center gap-1 rounded-full border px-1.5 py-px ${SLOT_STYLE[slot].pill}`}>
            <input type="checkbox" checked={slots.includes(slot)} onChange={() => toggleSlot(slot)} />
            {slot}
          </label>
        ))}
      </div>
      <div className="flex gap-1.5">
        <input type="date" aria-label="처방일자" className={`${inputClass} min-w-0 flex-1 text-xs`} value={date}
          onChange={(e) => setDate(e.target.value)} />
        <input type="number" min="1" max="3650" aria-label="복용일수" placeholder="일수"
          className={`${inputClass} w-20 text-xs`} value={days}
          onChange={(e) => setDays(e.target.value)} />
      </div>
      {error && <p className="text-xs font-bold text-red-500">{error.message}</p>}
      <div className="flex gap-1.5">
        <button disabled={busy}
          className="flex-1 rounded-xl bg-emerald-500 px-2 py-1.5 text-xs font-bold text-white hover:bg-emerald-400 disabled:opacity-50">
          저장!
        </button>
        <button type="button" onClick={onDone}
          className="rounded-xl bg-slate-200 px-2 py-1.5 text-xs font-bold text-slate-600 hover:bg-slate-300">
          취소
        </button>
      </div>
    </form>
  )
}

// 진찰 박스 한 장 (연필·지우개 버튼 포함)
function VisitBox({ visit, onChanged }) {
  const [editing, setEditing] = useState(false)
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState(null)
  if (editing) {
    return <VisitEditForm visit={visit} onDone={() => setEditing(false)} onChanged={onChanged} />
  }
  const title = visit.disease_name || '진찰 기록'
  const where = [visit.institution, visit.department, visit.visit_type].filter(Boolean).join(' · ')
  const cost = [visit.total_cost && `총 ${visit.total_cost}`, visit.self_cost && `본인 ${visit.self_cost}`]
    .filter(Boolean).join(' · ')

  async function remove() {
    setBusy(true)
    setError(null)
    try {
      await deleteCareVisit(visit.id)
      setConfirming(false)
      onChanged()
    } catch (err) {
      setError(err)
      setConfirming(false)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="flex overflow-hidden rounded-2xl border border-sky-200 bg-sky-50">
      <div className="min-w-0 flex-1 p-2.5">
        <p className="truncate text-sm font-bold text-slate-800" title={title}>{title}</p>
        {visit.disease_code && (
          <span className="mt-1 inline-block rounded-full border border-slate-200 bg-white px-1.5 py-px text-[11px] font-bold text-slate-500">
            {visit.disease_code}
          </span>
        )}
        {where && <p className="mt-1 truncate text-xs font-semibold text-slate-500" title={where}>🏥 {where}</p>}
        {cost && <p className="mt-0.5 text-xs font-semibold text-slate-500">💰 {cost}</p>}
        {confirming && (
          <div className="mt-2 flex items-center gap-2 rounded-xl bg-white/70 p-1.5 text-xs font-bold">
            <span className="flex-1 text-slate-600">정말 지울까요?</span>
            <button type="button" disabled={busy} onClick={remove}
              className="rounded-lg bg-red-500 px-2 py-1 text-white hover:bg-red-400 disabled:opacity-50">
              지우기
            </button>
            <button type="button" onClick={() => setConfirming(false)}
              className="rounded-lg bg-slate-200 px-2 py-1 text-slate-600 hover:bg-slate-300">
              취소
            </button>
          </div>
        )}
        {error && <p className="mt-1 text-xs font-bold text-red-500">삭제 실패: {error.message}</p>}
      </div>
      <div className="mr-1 flex flex-col" role="group" aria-label={`${title} 편집`}>
        <button
          type="button" title="고치기" aria-label={`${title} 고치기`}
          onClick={() => { setEditing(true); setConfirming(false); setError(null) }}
          className="flex flex-1 items-center rounded-tr-xl px-1.5 hover:bg-sky-100"
        >
          <svg width="15" height="15" viewBox="0 0 24 24" fill="#ffffff" stroke="#64748b" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
            <path d="M17 3a2.8 2.8 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z" />
          </svg>
        </button>
        <div className="h-[2px] rounded-full bg-white outline outline-1 outline-slate-200" aria-hidden />
        <button
          type="button" title="지우기" aria-label={`${title} 지우기`}
          onClick={() => { setConfirming((c) => !c); setError(null) }}
          className="flex flex-1 items-center rounded-br-xl px-1.5 hover:bg-sky-100"
        >
          <svg width="15" height="15" viewBox="0 0 24 24" fill="#ffffff" stroke="#64748b" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
            <path d="M3 6h18" />
            <path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2m3 0v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6" />
          </svg>
        </button>
      </div>
    </div>
  )
}

// 진찰 고치기 폼 (박스 자리에서 펼쳐진다)
function VisitEditForm({ visit, onDone, onChanged }) {
  const toInputDate = (yyyymmdd) => {
    const d = parseDay(yyyymmdd)
    if (!d) return ''
    const p = (n) => String(n).padStart(2, '0')
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
  }
  const [date, setDate] = useState(toInputDate(visit.visit_date))
  const [institution, setInstitution] = useState(visit.institution || '')
  const [department, setDepartment] = useState(visit.department || '')
  const [visitType, setVisitType] = useState(visit.visit_type || '외래')
  const [diseaseCode, setDiseaseCode] = useState(visit.disease_code || '')
  const [diseaseName, setDiseaseName] = useState(visit.disease_name || '')
  const [error, setError] = useState(null)
  const [busy, setBusy] = useState(false)

  async function submit(e) {
    e.preventDefault()
    setError(null)
    if (!institution.trim() || !diseaseName.trim()) {
      setError(new Error('병원·상병명을 모두 입력하세요.'))
      return
    }
    setBusy(true)
    try {
      await updateCareVisit(visit.id, {
        visit_date: (date || '').replaceAll('-', ''),
        institution: institution.trim(),
        department: department.trim(),
        visit_type: visitType,
        disease_code: diseaseCode.trim(),
        disease_name: diseaseName.trim(),
        visit_days: visit.visit_days || '',
      })
      onChanged()
      onDone()
    } catch (err) {
      setError(err)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form onSubmit={submit} className="space-y-2 rounded-2xl border border-sky-200 bg-white p-2.5">
      <input type="date" aria-label="진찰일자" className={`${inputClass} w-full text-xs`} value={date}
        onChange={(e) => setDate(e.target.value)} />
      <input className={`${inputClass} w-full text-xs`} placeholder="병원" value={institution}
        onChange={(e) => setInstitution(e.target.value)} />
      <input className={`${inputClass} w-full text-xs`} placeholder="상병명" value={diseaseName}
        onChange={(e) => setDiseaseName(e.target.value)} />
      <div className="flex gap-1.5">
        <input className={`${inputClass} min-w-0 flex-1 text-xs`} placeholder="진료과" value={department}
          onChange={(e) => setDepartment(e.target.value)} />
        <select aria-label="구분" className={`${inputClass} w-20 text-xs`} value={visitType}
          onChange={(e) => setVisitType(e.target.value)}>
          {['외래', '입원', '응급', '건강검진', '기타'].map((t) => (
            <option key={t} value={t}>{t}</option>
          ))}
        </select>
        <input className={`${inputClass} w-20 text-xs`} placeholder="상병코드" value={diseaseCode}
          onChange={(e) => setDiseaseCode(e.target.value)} />
      </div>
      {error && <p className="text-xs font-bold text-red-500">{error.message}</p>}
      <div className="flex gap-1.5">
        <button disabled={busy}
          className="flex-1 rounded-xl bg-sky-500 px-2 py-1.5 text-xs font-bold text-white hover:bg-sky-400 disabled:opacity-50">
          저장!
        </button>
        <button type="button" onClick={onDone}
          className="rounded-xl bg-slate-200 px-2 py-1.5 text-xs font-bold text-slate-600 hover:bg-slate-300">
          취소
        </button>
      </div>
    </form>
  )
}

// 약 직접 등록 폼 (위 약 추가·날짜 카드에서 함께 쓴다)
function MedAddForm({ date, onDone, onChanged }) {
  const [name, setName] = useState('')
  const [slots, setSlots] = useState(['아침'])
  const [days, setDays] = useState('3')
  const [error, setError] = useState(null)
  const [busy, setBusy] = useState(false)

  function toggle(slot) {
    setSlots((s) => (s.includes(slot) ? s.filter((x) => x !== slot) : [...s, slot]))
  }

  async function submit(e) {
    e.preventDefault()
    setError(null)
    // 체크박스를 다 풀면 서버가 422를 뱉으니 먼저 막는다
    if (!slots.length) {
      setError(new Error('복용 시간대를 하나 이상 고르세요.'))
      return
    }
    if (!name.trim()) {
      setError(new Error('약 이름을 입력하세요.'))
      return
    }
    setBusy(true)
    try {
      await addMedication({
        drug_id: null,
        product_name: name.trim(),
        time_slots: slots,
        dispense_date: (date || '').replaceAll('-', ''),
        days_total: (days || '').trim(),
      })
      onChanged()
      // 등록 뒤 패널을 닫지 않는다. 다음 입력을 위해 이름만 비운다
      setName('')
      setError(null)
    } catch (err) {
      setError(err)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form onSubmit={submit} className="space-y-2 rounded-2xl border border-amber-200 bg-white p-2.5">
      <input className={`${inputClass} w-full`} placeholder="약 이름 입력" value={name}
        onChange={(e) => setName(e.target.value)} />
      <div className="flex flex-wrap gap-2 text-xs font-bold">
        {TIME_SLOTS.map((slot) => (
          <label key={slot} className={`flex cursor-pointer items-center gap-1 rounded-full border px-2 py-1 ${SLOT_STYLE[slot].pill}`}>
            <input type="checkbox" checked={slots.includes(slot)} onChange={() => toggle(slot)} />
            {slot}
          </label>
        ))}
      </div>
      <label className="block text-xs font-semibold text-slate-500">복용일수
        <input type="number" min="1" max="3650" className={`${inputClass} mt-0.5 w-full`} value={days}
          onChange={(e) => setDays(e.target.value)} />
      </label>
      {error && <p className="text-xs font-bold text-red-500">저장 실패: {error.message}</p>}
      <div className="flex gap-2">
        <button disabled={busy}
          className="rounded-xl bg-emerald-500 px-3 py-1.5 text-xs font-bold text-white hover:bg-emerald-400 disabled:opacity-50">
          등록
        </button>
        <button type="button" onClick={onDone}
          className="rounded-xl bg-slate-200 px-3 py-1.5 text-xs font-bold text-slate-600 hover:bg-slate-300">
          취소
        </button>
      </div>
    </form>
  )
}

// 진찰 직접 등록 폼 (날짜 카드에서 펼쳐진다)
function VisitAddForm({ date, onDone, onChanged }) {
  const [institution, setInstitution] = useState('')
  const [department, setDepartment] = useState('')
  const [visitType, setVisitType] = useState('외래')
  const [diseaseCode, setDiseaseCode] = useState('')
  const [diseaseName, setDiseaseName] = useState('')
  const [error, setError] = useState(null)
  const [busy, setBusy] = useState(false)

  async function submit(e) {
    e.preventDefault()
    setError(null)
    if (!institution.trim() || !diseaseName.trim()) {
      setError(new Error('병원·상병명을 모두 입력하세요.'))
      return
    }
    setBusy(true)
    try {
      await addCareVisit({
        visit_date: (date || '').replaceAll('-', ''),
        institution: institution.trim(),
        department: department.trim(),
        visit_type: visitType,
        disease_code: diseaseCode.trim(),
        disease_name: diseaseName.trim(),
        visit_days: '',
      })
      onChanged()
      // 등록 뒤 패널을 닫지 않는다. 다음 입력을 위해 입력값을 비운다
      setInstitution('')
      setDepartment('')
      setDiseaseCode('')
      setDiseaseName('')
      setError(null)
    } catch (err) {
      setError(err)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form onSubmit={submit} className="space-y-2 rounded-2xl border border-sky-200 bg-white p-2.5">
      <input className={`${inputClass} w-full`} placeholder="병원 (예: 서울의원)" value={institution}
        onChange={(e) => setInstitution(e.target.value)} />
      <input className={`${inputClass} w-full`} placeholder="상병명 (예: 허리통증)" value={diseaseName}
        onChange={(e) => setDiseaseName(e.target.value)} />
      <div className="flex items-center gap-2" aria-hidden>
        <span className="flex-1 border-t border-dashed border-slate-300" />
        <span className="text-[11px] font-bold text-slate-400">선택사항</span>
        <span className="flex-1 border-t border-dashed border-slate-300" />
      </div>
      <input className={`${inputClass} w-full`} placeholder="진료과" value={department}
        onChange={(e) => setDepartment(e.target.value)} />
      <select aria-label="구분" className={`${inputClass} w-full`} value={visitType}
        onChange={(e) => setVisitType(e.target.value)}>
        {['외래', '입원', '응급', '건강검진', '기타'].map((t) => (
          <option key={t} value={t}>{t}</option>
        ))}
      </select>
      <input className={`${inputClass} w-full`} placeholder="상병코드" value={diseaseCode}
        onChange={(e) => setDiseaseCode(e.target.value)} />
      {error && <p className="text-xs font-bold text-red-500">저장 실패: {error.message}</p>}
      <div className="flex gap-2">
        <button disabled={busy}
          className="rounded-xl bg-sky-500 px-3 py-1.5 text-xs font-bold text-white hover:bg-sky-400 disabled:opacity-50">
          등록
        </button>
        <button type="button" onClick={onDone}
          className="rounded-xl bg-slate-200 px-3 py-1.5 text-xs font-bold text-slate-600 hover:bg-slate-300">
          취소
        </button>
      </div>
    </form>
  )
}
