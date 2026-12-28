import { useState } from 'react'
import { OK, useDialog } from './dialog.jsx'
import { DAYS_CHOICES, LABELS, TIMES_CHOICES, UNITS, amountChoices, validate, withCurrent } from './drugFields.js'

// 분석 결과 한 줄의 '수정' 칸: 저장한 기록 표와 같은 검사(validate)·단위 목록을 쓴다 (약 봉투 화면·채팅 사진 카드가 같이 씀)
export default function DrugEditor({ drug, chosen, nameEditable, onSave, onCancel }) {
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
