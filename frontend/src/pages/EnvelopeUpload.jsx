import { Fragment, useEffect, useRef, useState } from 'react'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import DrugNameLink from '../components/drug/DrugNameLink.jsx'
import { OK, useDialog } from '../components/envelope/dialog.jsx'
import {
  DAYS_CHOICES,
  LABELS,
  TIMES_CHOICES,
  UNITS,
  amountChoices,
  fromInput,
  sameKey,
  toInput,
  toMedication,
  validate,
  withCurrent,
} from '../components/envelope/drugFields.js'
import { addMedication, findHumanDrugIds, listMedications } from '../api'
import {
  chooseName,
  clearNameCheck,
  editDrug,
  recheckName,
  setDispenseDate,
  startAnalysis,
  useEnvelopeAnalysis,
} from '../hooks/envelopeAnalysis.js'
import { buttonClass } from '../styles/classes.js'

// 복용방법 한 줄: '1회 1정 · 하루 3번 · 7일 · 식후 30분'. 읽지 못한 값은 빼고, 하나도 없으면 null
// 흐린 글자라 지운 값(unclear_fields)은 그 값만 '읽지 못했어요'로 보여 준다
// 단위를 모를 때 '혹시 이 약인가요?'에서 고른 이름이 있으면 그 이름의 제형 단위(suggestion_units)로 채운다. 취소하면 다시 비움
function dosageText(drug, chosen) {
  const unclear = drug.unclear_fields ?? []
  const parts = []
  const unit = drug.unit ?? (chosen ? drug.suggestion_units?.[chosen] : null) ?? ''
  if (drug.amount) parts.push(`1회 ${drug.amount}${unit}`)
  else if (unclear.includes('amount')) parts.push('1회 양 읽지 못했어요')
  if (drug.times_per_day) parts.push(`하루 ${drug.times_per_day}번`)
  else if (unclear.includes('times_per_day')) parts.push('하루 횟수 읽지 못했어요')
  if (drug.days) parts.push(`${drug.days}일`)
  else if (unclear.includes('days')) parts.push('일수 읽지 못했어요')
  if (drug.timing) parts.push(drug.timing)
  return parts.length ? parts.join(' · ') : null
}

// 분석 결과의 약 하나 → 저장할 기록 (사용자 결정: '혹시 이 약인가요?'에서 고른 이름이 있으면 그 이름,
// 흐려서 못 읽은 약은 사진에서 읽은 글자('?래신정')로 저장). 사진과 읽은 글자 전체는 보내지 않는다
function recordOf(drug, chosen) {
  const read = drug.name ? `${drug.name}${drug.truncated ? '…' : ''}` : drug.read_text
  let status = 'unchecked'
  if (chosen) status = 'chosen'
  else if (drug.verified) status = 'verified'
  else if (drug.unclear) status = 'unclear'
  else if (drug.not_found) status = 'not_found'
  return {
    name: chosen ?? read ?? null,
    status,
    amount: drug.amount ?? null,
    unit: drug.unit ?? (chosen ? drug.suggestion_units?.[chosen] : null) ?? null,
    times_per_day: drug.times_per_day ?? null,
    days: drug.days ?? null,
    timing: drug.timing ?? null,
  }
}

// '수정'으로 고친 칸을 분석 결과의 약에 덮어쓴다 (화면·저장·내 약 목록이 모두 고친 값을 쓰게).
// 고친 칸은 '읽지 못했어요'에서 빼고, 이름을 실제로 바꿨을 때만 '직접 고침'으로 본다(흐림·잘림 표시는 지움).
// '현재 허가 목록에 없는 약이에요.'(not_found)는 사진에서 읽은 이름으로 찾은 결과라 고쳐도 그대로 둔다 (사용자 결정).
// 그 밖의 약은 고친 이름으로 약 데이터를 다시 찾은 결과(check)로 확인됨·'혹시 이 약인가요?'·허가 목록 안내를 바꾼다 (사용자 결정)
function applyEdit(drug, edit, check) {
  if (!edit) return drug
  const text = (v) => String(v ?? '').trim() || null
  const num = (v) => (text(v) === null ? null : Number(v))
  const out = {
    ...drug,
    amount: text(edit.amount),
    unit: text(edit.unit),
    times_per_day: num(edit.times_per_day),
    days: num(edit.days),
    timing: text(edit.timing),
  }
  out.unclear_fields = (drug.unclear_fields ?? []).filter((k) => out[k] == null)
  const name = edit.name?.trim()
  if (name && name !== (drug.name ?? '').trim()) {
    Object.assign(out, { name, edited: true, unclear: false, truncated: false, verified: false })
    const found = !drug.not_found && check?.name === name && check.status === 'done' ? check.result : null
    if (found)
      Object.assign(out, {
        verified: found.verified,
        suggestions: found.suggestions,
        suggestion_units: found.suggestion_units,
        not_found: found.not_found,
      })
  }
  return out
}

// 이름을 직접 고칠 수 있는 약: '혹시 이 약인가요?' 버튼도 없고 확인됨도 아닌 약 (사용자 결정. 복용방법은 모든 약을 고칠 수 있음)
const canEditName = (drug) => !drug.verified && !(drug.suggestions?.length > 0)

// 분석 결과 한 줄의 '수정' 칸: 저장한 기록 표와 같은 검사(validate)·단위 목록을 쓴다
function DrugEditor({ drug, chosen, nameEditable, onSave, onCancel }) {
  const [draft, setDraft] = useState(() => ({
    ...(nameEditable ? { name: drug.name ?? '' } : {}),
    amount: drug.amount != null ? String(drug.amount) : '',
    unit: drug.unit ?? (chosen ? drug.suggestion_units?.[chosen] : null) ?? '',
    times_per_day: drug.times_per_day != null ? String(drug.times_per_day) : '',
    days: drug.days != null ? String(drug.days) : '',
    timing: drug.timing ?? '',
  }))
  const [errors, setErrors] = useState({})
  const [ask, dialog] = useDialog()

  function save() {
    // 이름을 고칠 수 없는 약은 이름 검사를 건너뛴다
    const found = validate(nameEditable ? draft : { ...draft, name: '-' })
    setErrors(found)
    if (Object.keys(found).length === 0) onSave(draft)
  }

  const change = (key) => (e) => {
    setDraft((d) => ({ ...d, [key]: e.target.value }))
    setErrors(({ [key]: _, ...rest }) => rest)
  }
  const input = (key, props = {}) => (
    <input
      value={draft[key]}
      onChange={change(key)}
      aria-label={LABELS[key]}
      aria-invalid={Boolean(errors[key])}
      className={`rounded border px-1.5 py-1 text-sm ${errors[key] ? 'border-red-400 bg-red-50' : 'border-slate-300 bg-white'} ${props.className ?? 'w-16'}`}
      {...props}
    />
  )
  // 숫자 고르는 칸. 못 읽은 값은 '선택'(빈 값)으로 둔다. 목록 밖 값(사진에서 읽은 하루 4번 등)은 목록에 넣어 둔다
  const choice = (key, choices) => {
    const current = String(draft[key] ?? '')
    // 목록에 있는 값은 목록의 글자로 맞춘다 ('1.0' → '1')
    const value = choices.find((c) => current !== '' && Number(c) === Number(current)) ?? current
    return (
      <select
        value={value}
        onChange={change(key)}
        aria-label={LABELS[key]}
        aria-invalid={Boolean(errors[key])}
        className={`rounded border px-1 py-1 text-sm ${errors[key] ? 'border-red-400 bg-red-50' : 'border-slate-300 bg-white'}`}
      >
        <option value="">선택</option>
        {withCurrent(choices, current).map((c) => (
          <option key={c} value={c}>
            {c}
          </option>
        ))}
      </select>
    )
  }
  return (
    <div className="space-y-2 rounded border border-slate-200 bg-slate-50 p-3 text-sm">
      {dialog}
      {nameEditable && (
        <label className="flex items-center gap-2">
          <span className="w-16 shrink-0 text-slate-500">약 이름</span>
          {input('name', { className: 'w-full', placeholder: '봉투에 적힌 약 이름' })}
        </label>
      )}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <span className="flex items-center gap-1">
          <span className="text-slate-500">1회</span>
          {choice('amount', amountChoices(draft.unit))}
          <select
            value={draft.unit}
            onChange={(e) => {
              // 단위가 있던 약에서 '단위'(아무것도 안 고름)를 고르면 다시 고르라고 알리고 원래 단위로 둔다 (저장한 기록 표와 같음)
              if (e.target.value === '' && draft.unit) {
                ask('단위를 다시 골라 주세요.', OK)
                return
              }
              change('unit')(e)
            }}
            aria-label={LABELS.unit}
            className="rounded border border-slate-300 px-1 py-1"
          >
            <option value="">단위</option>
            {UNITS.map((u) => (
              <option key={u} value={u}>
                {u}
              </option>
            ))}
          </select>
        </span>
        <span className="flex items-center gap-1">
          <span className="text-slate-500">하루</span>
          {choice('times_per_day', TIMES_CHOICES)}
          <span className="text-slate-500">번</span>
        </span>
        <span className="flex items-center gap-1">
          {choice('days', DAYS_CHOICES)}
          <span className="text-slate-500">일</span>
        </span>
        {input('timing', { className: 'w-24', placeholder: '식후 30분' })}
      </div>
      {Object.keys(errors).length > 0 && (
        <ul className="space-y-0.5 text-xs text-red-600" role="alert">
          {Object.entries(errors).map(([key, message]) => (
            <li key={key}>
              {LABELS[key]}: {message}
            </li>
          ))}
        </ul>
      )}
      <div className="flex gap-1">
        <button type="button" onClick={save} className="rounded bg-emerald-600 px-3 py-1 text-white hover:bg-emerald-700">
          고치기
        </button>
        <button type="button" onClick={onCancel} className="rounded px-3 py-1 text-slate-500 hover:bg-slate-100">
          취소
        </button>
      </div>
    </div>
  )
}

function Unread() {
  return <span className="text-slate-400">읽지 못했어요</span>
}

// 약 이름 칸: 읽은 이름 + (약 데이터에 똑같은 약이 있으면) 확인됨 표시, 없으면 '혹시 이 약인가요?' 버튼.
// 고른 이름은 화면에서만 바꾸고 저장하지 않는다. 버튼 줄은 그대로 두고 고른 버튼만 색을 채우며,
// 고른 버튼을 다시 누르면 선택을 취소한다. 고르면 사진에서 읽은 글자를 아래에 작게 남긴다 (봉투와 비교하게)
// 이름에 흐린 글자가 있었던 약(unclear)은 이름 대신 '글자가 흐려서 읽을 수 없어요'를 보여 주고, 그 아래에
// 흐린 글자를 '?'로 바꾼 사진 글자(read_text)를 보여 준 뒤 제안 버튼을 둔다 — 봉투의 실제 글자와 비교해 고르게
// 상세 화면을 열 수 있는 이름: 고른 이름, 아니면 약 데이터에 똑같이 있는(확인됨) 이름. 잘린 이름·흐린 이름은 없음
function linkName(drug, chosen) {
  if (chosen) return chosen
  return drug.verified && !drug.truncated ? drug.name : null
}

function DrugName({ drug, chosen, onChoose, drugId, check, onRecheck }) {
  if (!drug.name && !drug.unclear) return <Unread />
  // 봉투에 '...'으로 잘려 인쇄된 이름은 잘린 표시(…)를 붙여 보여 준다
  const name = drug.name && drug.truncated ? `${drug.name}…` : drug.name
  // 비교용 사진 글자: 흐린 약은 항상, 또렷한 약은 다른 이름을 골랐을 때만
  const readText = name ? (chosen ? name : null) : drug.read_text
  return (
    <div className="space-y-1">
      <p>
        {chosen || name ? (
          <DrugNameLink id={drugId}>{chosen ?? name}</DrugNameLink>
        ) : (
          <span className="text-amber-700">⚠ 글자가 흐려서 읽을 수 없어요</span>
        )}
        {!chosen && drug.truncated && <span className="ml-2 text-xs text-amber-700">이름이 잘려 있어요</span>}
        {chosen && <span className="ml-2 text-xs text-emerald-700">✔ 고른 이름</span>}
        {!chosen && drug.edited && <span className="ml-2 text-xs text-sky-700">✎ 직접 고침</span>}
        {!chosen && drug.verified && <span className="ml-2 text-xs text-emerald-700">✔ 약 데이터에 있어요</span>}
      </p>
      {!chosen && drug.not_found && <p className="text-xs text-slate-500">현재 허가 목록에 없는 약이에요.</p>}
      {check?.status === 'loading' && <p className="text-xs text-slate-500">고친 이름으로 약 데이터에서 찾는 중…</p>}
      {check?.status === 'error' && (
        <p className="text-xs text-amber-700">
          고친 이름으로 약 데이터를 찾지 못했어요.
          <button type="button" onClick={onRecheck} className="ml-2 underline hover:text-amber-900">
            다시 찾기
          </button>
        </p>
      )}
      {readText && <p className="text-xs text-slate-500">사진에서 읽은 글자: {readText}</p>}
      {drug.suggestions?.length > 0 && (
        <div className="flex flex-wrap items-center gap-1 text-xs">
          <span className="text-slate-500">혹시 이 약인가요?</span>
          {drug.suggestions.map((name) => {
            const picked = name === chosen
            return (
              <button
                key={name}
                type="button"
                aria-pressed={picked}
                onClick={() => onChoose(picked ? null : name)}
                className={`rounded-full border border-emerald-600 px-2 py-0.5 ${
                  picked ? 'bg-emerald-600 text-white hover:bg-emerald-700' : 'text-emerald-700 hover:bg-emerald-50'
                }`}
              >
                {name}
              </button>
            )
          })}
        </div>
      )}
    </div>
  )
}

// 읽은 글자 한 줄: 흐린 글자(marks의 위치)만 노란 배경으로 칠한다. 글자는 바꾸지 않는다
function MarkedLine({ line, marks }) {
  const marked = new Set(marks)
  const pieces = []
  for (let i = 0; i < line.length; i++) {
    const isMarked = marked.has(i)
    const last = pieces[pieces.length - 1]
    if (last && last.marked === isMarked) last.text += line[i]
    else pieces.push({ text: line[i], marked: isMarked })
  }
  return (
    <span className="block">
      {pieces.map((p, i) =>
        p.marked ? (
          <mark key={i} className="rounded-sm bg-yellow-200 text-slate-700">
            {p.text}
          </mark>
        ) : (
          <span key={i}>{p.text}</span>
        ),
      )}
    </span>
  )
}

// 분석 단계 (서버가 보내는 step 값과 같은 순서)
const STEPS = [
  ['prepare', '사진 준비'],
  ['read', '글자 읽기'],
  ['match', '약 데이터 찾기'],
  ['finish', '정리'],
]

// 진행 상황: 끝난 단계는 ✔, 지금 단계는 ⏳와 자세한 상황, 남은 단계는 흐리게.
// 글자 읽기는 첫 줄이 나오기 전(사진을 살펴보는 20~30초)에는 지난 초를, 그다음은 읽은 줄 수를 보여 준다 (사용자 결정).
// 읽은 글자 내용은 개인정보가 있어 다 끝나기 전에는 보여 주지 않는다
// readSince: 글자 읽기를 시작한 시각. 다른 화면에 갔다 와도 초를 이어서 센다
function Progress({ step, lines, readSince }) {
  const elapsed = () => (readSince ? Math.floor((Date.now() - readSince) / 1000) : 0)
  const [seconds, setSeconds] = useState(elapsed)
  const looking = step === 'read' && !lines
  useEffect(() => {
    if (!looking) return
    setSeconds(elapsed())
    const timer = setInterval(() => setSeconds(elapsed()), 1000)
    return () => clearInterval(timer)
  }, [looking, readSince])
  const current = STEPS.findIndex(([key]) => key === step)
  return (
    <ol className="space-y-1 rounded-lg border border-slate-200 bg-white p-4 text-sm" aria-live="polite">
      {STEPS.map(([key, label], i) => {
        const done = i < current
        const now = i === current
        let detail = null
        if (now && key === 'read') detail = lines ? `${lines}줄 읽었어요` : `사진을 살펴보는 중… ${seconds}초`
        return (
          <li key={key} className={done ? 'text-emerald-700' : now ? 'font-medium text-slate-800' : 'text-slate-400'}>
            <span className="inline-block w-5">{done ? '✔' : now ? '⏳' : '·'}</span>
            {label}
            {detail && <span className="ml-2 text-slate-500">{detail}</span>}
          </li>
        )
      })}
    </ol>
  )
}

export default function EnvelopeUpload() {
  const [file, setFile] = useState(null)
  // '사진 업로드' 버튼이 '파일 선택' 칸의 사진 고르는 창을 연다
  const fileInput = useRef(null)
  // 분석 결과·진행 상황·고른 이름·저장했는지는 화면 밖(hooks/envelopeAnalysis)에 둔다.
  // 다른 화면에 갔다 와도 분석이 계속되고, 결과는 새로고침해도 탭을 닫기 전까지 남는다 (사용자 결정 B)
  const state = useEnvelopeAnalysis()
  const { chosen, progress } = state
  const [ask, dialog] = useDialog()
  // '수정'을 연 줄 번호 (한 번에 한 줄)
  const [editing, setEditing] = useState(null)
  // '내 약 목록에 추가' 전에 고쳐야 하는 줄 번호 (노란 배경)
  const [needFix, setNeedFix] = useState([])
  const [adding, setAdding] = useState({ busy: false, error: null })
  const dateInput = useRef(null)

  // 조제일자: 직접 고른 날짜 → 봉투에서 읽은 날짜 → 오늘 (사용자 결정)
  const readDate = state.data?.dispense_date ?? null
  const now = new Date()
  const today = `${now.getFullYear()}${String(now.getMonth() + 1).padStart(2, '0')}${String(now.getDate()).padStart(2, '0')}`
  const date = state.dispenseDate ?? readDate ?? today
  const dateSource = state.dispenseDate ? 'edited' : readDate ? 'photo' : 'saved'

  // 분석 결과를 바로 내 약 목록에 넣는다 (저장한 기록 표의 '내 약 목록에 추가'와 같은 순서·같은 값, 저장 기록에는 넣지 않음)
  async function addToMedications() {
    setAdding({ busy: false, error: null })
    const rows = drugs.map((d, i) => ({ index: i, ...recordOf(d, chosen[i]) }))
    // 고쳐야 할 것: 이름(흐림·없음)과 하루 횟수. 이름은 고칠 수 있는 약이면 '수정', 아니면 '혹시 이 약인가요?'에서 고르기
    const problems = rows
      .map((r) => {
        const why = []
        if (r.status === 'unclear' || !r.name)
          why.push(canEditName(original[r.index]) ? "약 이름 ('수정')" : "약 이름 ('혹시 이 약인가요?'에서 고르기)")
        if (!r.times_per_day) why.push("하루 횟수 ('수정')")
        return [r, why]
      })
      .filter(([, why]) => why.length)
    setNeedFix(problems.map(([r]) => r.index))
    if (problems.length) {
      await ask(
        <>
          <p>아래 약을 먼저 고쳐 주세요.</p>
          <ul className="mt-2 space-y-0.5 text-left text-xs text-slate-600">
            {problems.map(([r, why]) => (
              <li key={r.index}>
                · {r.status === 'unclear' ? '흐린 이름' : (r.name ?? '이름 없음')}: {why.join(', ')}
              </li>
            ))}
          </ul>
        </>,
        OK,
      )
      return
    }
    // 조제일자를 봉투에서 못 읽어 오늘 날짜를 넣었으면 맞는지 한 번 묻는다 (저장한 기록 표와 같음)
    if (dateSource === 'saved') {
      const pick = await ask(`조제일자를 봉투에서 읽지 못해 오늘(${toInput(date)})로 넣었어요. 이 날짜로 추가할까요?`, [
        { label: '날짜 바꾸기', value: 'change' },
        { label: '이대로 추가', tone: 'primary', value: 'ok' },
      ])
      if (pick === 'change') {
        dateInput.current?.focus()
        dateInput.current?.showPicker?.()
      }
      if (pick !== 'ok') return
    }
    setAdding({ busy: true, error: null })
    try {
      // 이미 내 약 목록에 같은 약이 있으면 한 번 묻는다
      const { items } = await listMedications()
      const have = new Set(items.flatMap((m) => [m.drug_name, m.product_name]).filter(Boolean).map(sameKey))
      const dups = rows.filter((r) => have.has(sameKey(r.name)))
      let targets = rows
      if (dups.length) {
        const pick = await ask(
          <>
            <p>이미 내 약 목록에 있는 약이에요.</p>
            <ul className="mt-2 space-y-0.5 text-left text-xs text-slate-600">
              {dups.map((r) => (
                <li key={r.index}>· {r.name}</li>
              ))}
            </ul>
          </>,
          [
            { label: '취소', value: null },
            { label: '겹치는 약 빼고 추가', tone: 'primary', value: 'skip' },
            { label: '그래도 모두 추가', tone: 'primary', value: 'all' },
          ],
        )
        if (!pick) return
        if (pick === 'skip') targets = rows.filter((r) => !dups.includes(r))
      }
      if (!targets.length) {
        await ask('추가할 약이 없어요.', OK)
        return
      }
      const failed = []
      for (const r of targets) {
        try {
          await addMedication(toMedication(r, date))
        } catch {
          failed.push(r.name)
        }
      }
      const added = targets.length - failed.length
      await ask(
        failed.length
          ? `${added}개를 추가했어요. 추가하지 못한 약: ${failed.join(', ')}`
          : `${added}개를 내 약 목록에 추가했어요. '내 정보' 화면에서 볼 수 있어요.`,
        OK,
      )
    } catch (error) {
      setAdding({ busy: false, error })
      return
    } finally {
      setAdding((a) => ({ ...a, busy: false }))
    }
  }

  function submit(e) {
    e.preventDefault()
    setAdding({ busy: false, error: null })
    setEditing(null)
    setNeedFix([])
    startAnalysis(file)
  }

  // 분석 결과 원본과, '수정'으로 고친 칸을 덮어쓴 약 (화면·저장·내 약 목록은 고친 약을 쓴다)
  const original = state.data?.drugs ?? []
  const drugs = original.map((d, i) => applyEdit(d, state.edits[i], state.checks[i]))
  // 화면에 보이는 이름으로 다시 찾은 것만 (이름을 원래대로 되돌렸으면 보이지 않음)
  const checkOf = (i) => (state.checks[i] && state.checks[i].name === drugs[i].name ? state.checks[i] : null)

  // 약 이름 → 약 번호 (이름을 누르면 상세 정보 창을 띄우려고). 확인됨·고른 이름만
  const [drugIds, setDrugIds] = useState({})
  const linkNames = [...new Set(drugs.map((d, i) => linkName(d, chosen[i])).filter(Boolean))]
  const missing = linkNames.filter((n) => !(n in drugIds))
  // 찾을 이름이 바뀔 때만 다시 묻는다 (배열은 매번 새로 만들어져서 글자로 바꿔 비교)
  const missingKey = missing.length ? JSON.stringify(missing) : ''
  useEffect(() => {
    if (!missingKey) return
    const names = JSON.parse(missingKey)
    findHumanDrugIds(names)
      // 못 찾은 이름은 null로 기억해 다시 묻지 않는다. 실패하면 링크 없이 이름만 보여 준다
      .then((body) => setDrugIds((m) => ({ ...m, ...Object.fromEntries(names.map((n) => [n, body.ids[n] ?? null])) })))
      .catch(() => {})
  }, [missingKey])

  return (
    // 오른쪽 '저장한 기록' 표는 화면에서 뺐다 (사용자 결정, 서버의 저장 기록 API는 그대로)
    <div className="max-w-2xl">
      <div className="min-w-0 space-y-4">
        <PageTitle>약 봉투 사진 분석</PageTitle>
        <p className="text-sm text-slate-500">사진은 서버에 저장하지 않고, 약 이름과 복용방법만 보여줍니다.</p>
        <form onSubmit={submit} className="flex items-center gap-2">
          <input ref={fileInput} type="file" accept="image/*" required onChange={(e) => setFile(e.target.files[0])} className="text-sm" />
          <button
            type="button"
            onClick={() => fileInput.current?.click()}
            disabled={state.loading}
            className="rounded border border-emerald-600 bg-white px-4 py-2 text-sm font-medium text-emerald-700 hover:bg-emerald-50 disabled:opacity-50"
          >
            사진 업로드
          </button>
          <button className={buttonClass} disabled={!file || state.loading}>분석</button>
        </form>
        {state.loading && <Progress step={progress.step} lines={progress.lines} readSince={progress.readSince} />}
        <ErrorMessage error={state.error} />
        {/* OCR 서버가 보낸 오류 문장 (사용자 결정: 원인을 볼 수 있게 작은 회색 글씨로) */}
        {state.error?.details?.server_message && (
          <p className="-mt-1 px-3 text-xs text-slate-400">OCR 서버 내용: {state.error.details.server_message}</p>
        )}
        {state.interrupted && (
          <p className="rounded border border-amber-200 bg-amber-50 p-3 text-sm text-amber-800">
            분석하는 중에 새로고침해서 분석이 멈췄어요. 사진을 다시 골라 분석해 주세요.
          </p>
        )}
        {state.data && (
          <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
            <p className="font-semibold">찾은 약 {drugs.length}개</p>
            {drugs.length > 0 ? (
              <table className="w-full text-sm">
                <thead>
                  <tr className="border-b border-slate-200 text-left text-slate-500">
                    <th className="py-2 pr-4 font-medium">약 이름</th>
                    <th className="py-2 font-medium">복용방법</th>
                    <th className="py-2" aria-label="수정" />
                  </tr>
                </thead>
                <tbody>
                  {drugs.map((drug, i) => (
                    <Fragment key={i}>
                      <tr className={`border-b border-slate-100 last:border-0 ${needFix.includes(i) ? 'bg-amber-50' : ''}`}>
                        <td className="py-2 pr-4">
                          <DrugName
                            drug={drug}
                            chosen={chosen[i]}
                            onChoose={(name) => chooseName(i, name)}
                            drugId={drugIds[linkName(drug, chosen[i])]}
                            check={checkOf(i)}
                            onRecheck={() => recheckName(i, drug.name)}
                          />
                        </td>
                        <td className="py-2">{dosageText(drug, chosen[i]) ?? <Unread />}</td>
                        <td className="py-2 pl-2 text-right align-top">
                          {editing !== i && (
                            <button
                              type="button"
                              onClick={() => setEditing(i)}
                              className="whitespace-nowrap rounded border border-slate-300 px-2 py-1 text-xs text-slate-600 hover:bg-slate-50"
                            >
                              수정
                            </button>
                          )}
                        </td>
                      </tr>
                      {editing === i && (
                        <tr>
                          <td colSpan={3} className="pb-3">
                            <DrugEditor
                              drug={drug}
                              chosen={chosen[i]}
                              nameEditable={canEditName(original[i])}
                              onSave={(values) => {
                                editDrug(i, values)
                                // 허가 목록에 없는 약이 아니면, 이름을 실제로 바꿨을 때 고친 이름으로 약 데이터를 다시 찾는다 (사용자 결정)
                                const name = values.name?.trim()
                                if (name !== undefined && !original[i].not_found) {
                                  const prev = state.checks[i]
                                  if (!name || name === (original[i].name ?? '').trim()) clearNameCheck(i)
                                  else if (prev?.name !== name || prev.status === 'error') recheckName(i, name)
                                }
                                setEditing(null)
                                setNeedFix((list) => list.filter((n) => n !== i))
                              }}
                              onCancel={() => setEditing(null)}
                            />
                          </td>
                        </tr>
                      )}
                    </Fragment>
                  ))}
                </tbody>
              </table>
            ) : (
              <p className="text-sm text-slate-500">사진에서 약 이름이나 복용방법을 찾지 못했어요. 봉투가 잘 보이게 다시 찍어 주세요.</p>
            )}
            {drugs.length > 0 && (
              <>
                <label className="flex flex-wrap items-center gap-2 text-sm">
                  <span className="text-slate-600">조제일자</span>
                  <input
                    ref={dateInput}
                    type="date"
                    value={toInput(date)}
                    onChange={(e) => e.target.value && setDispenseDate(fromInput(e.target.value))}
                    className="rounded border border-slate-300 px-2 py-1"
                  />
                  <span className={`text-xs ${dateSource === 'saved' ? 'text-amber-700' : 'text-slate-400'}`}>
                    ({{ photo: '봉투에서 읽음', saved: '봉투에서 못 읽어 오늘 날짜', edited: '직접 고름' }[dateSource]})
                  </span>
                </label>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={addToMedications}
                    disabled={adding.busy}
                    className={buttonClass}
                  >
                    {adding.busy ? '추가하는 중…' : '내 약 목록에 추가'}
                  </button>
                  {dialog}
                </div>
                <p className="text-xs text-slate-500">'혹시 이 약인가요?'에서 고른 이름과 '수정'으로 고친 값으로 추가돼요. 사진과 읽은 글자는 저장하지 않아요.</p>
              </>
            )}
            <ErrorMessage error={adding.error} />
            {/* 화면에 약 이름이나 사진에서 읽은 글자가 하나라도 있을 때만 (비교할 정보가 있을 때만) */}
            {drugs.some((d) => d.name || d.read_text) && (
              <p className="text-xs text-slate-500">글자를 잘못 읽었을 수 있어요. 봉투와 꼭 비교해 보세요.</p>
            )}
            {state.data.lines?.length > 0 && (
              <details className="text-sm">
                <summary className="cursor-pointer text-slate-600">읽은 글자 전체 보기</summary>
                <p className="mt-2 text-xs text-slate-500">
                  <mark className="rounded-sm bg-yellow-200 px-0.5 text-slate-700">노란색</mark> 글자는 흐려서 틀렸을 수 있어요.
                </p>
                <pre className="mt-1 whitespace-pre-wrap rounded bg-slate-50 p-3 text-xs text-slate-700">
                  {state.data.lines.map((line, i) => (
                    <MarkedLine key={i} line={line} marks={state.data.line_marks?.[i] ?? []} />
                  ))}
                </pre>
              </details>
            )}
          </div>
        )}
      </div>
    </div>
  )
}
