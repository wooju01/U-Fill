// 약 봉투 분석 결과의 '수정' 칸 검사·단위 목록과 '내 약 목록에 추가' 값 만들기 (약 봉투 화면·채팅 사진 카드가 같이 씀)

// 단위 고르기 목록 (사용자 결정)
export const UNITS = ['정', '캡슐', '포', 'mL', '매']
// 1회 양: 숫자(소수 둘째 자리까지), 0보다 크고 100 이하
const AMOUNT = /^\d{1,3}(\.\d{1,2})?$/
const AMOUNT_MAX = 100
// '수정' 칸의 고르기 목록 (사용자 결정: 하루 1~3번, 1~30일, 1회 양은 0.5 단위)
const range = (from, to, step = 1) => Array.from({ length: Math.round((to - from) / step) + 1 }, (_, i) => String(from + i * step))
export const TIMES_CHOICES = range(1, 3)
export const DAYS_CHOICES = range(1, 30)
// 정·캡슐·포·매: 0.25~3은 자주 쓰는 값, 그 위는 4·5. 물약(mL)은 1~20을 0.5 단위로
const PIECE_AMOUNTS = ['0.25', '0.5', '0.75', '1', '1.5', '2', '2.5', '3', '4', '5']
const ML_AMOUNTS = range(1, 20, 0.5)
export const amountChoices = (unit) => (unit === 'mL' ? ML_AMOUNTS : PIECE_AMOUNTS)

// 목록 + 지금 값. 사진에서 읽은 값이 목록 밖이어도(하루 4번, 60일분) 지우지 않고 목록에 넣어 둔다
export function withCurrent(choices, current) {
  const v = String(current ?? '').trim()
  if (!v || choices.some((c) => Number(c) === Number(v))) return choices
  return [...choices, v].sort((x, y) => Number(x) - Number(y))
}

export const LABELS = { name: '약 이름', amount: '1회 양', unit: '단위', times_per_day: '하루 횟수', days: '일수', timing: '복용 시간' }

// 고친 칸 검사 → { 칸: 안내 } (문제 없으면 빈 객체). 빈 칸은 '읽지 못함'이라 이름 말고는 비워도 된다
export function validate(draft) {
  const errors = {}
  const text = (k) => String(draft[k] ?? '').trim()
  const whole = (k, min, max) => {
    const v = text(k)
    if (v && (!/^\d+$/.test(v) || Number(v) < min || Number(v) > max)) errors[k] = `${min}~${max} 사이의 숫자로 적어 주세요`
  }
  if (!text('name')) errors.name = '약 이름을 적어 주세요'
  else if (text('name').length > 200) errors.name = '200자 이하로 적어 주세요'
  const amount = text('amount')
  if (amount && (!AMOUNT.test(amount) || Number(amount) <= 0 || Number(amount) > AMOUNT_MAX))
    errors.amount = `0보다 크고 ${AMOUNT_MAX} 이하인 숫자로 적어 주세요 (예: 1, 0.5)`
  whole('times_per_day', 1, 24)
  whole('days', 1, 3650)
  if (text('timing').length > 50) errors.timing = '50자 이하로 적어 주세요'
  return errors
}

// 'YYYYMMDD' ↔ 날짜 칸('YYYY-MM-DD')
export const toInput = (d) => `${d.slice(0, 4)}-${d.slice(4, 6)}-${d.slice(6, 8)}`
export const fromInput = (v) => v.replaceAll('-', '')

// 하루 횟수 → 복용 시간대 (사용자 결정: 1→아침, 2→아침·저녁, 3→아침·점심·저녁, 4 이상→전부)
function slotsOf(times) {
  if (times <= 1) return ['아침']
  if (times === 2) return ['아침', '저녁']
  if (times === 3) return ['아침', '점심', '저녁']
  return ['아침', '점심', '저녁', '자기전']
}

// 같은 약인지 비교할 이름: 괄호 속(성분)과 띄어쓰기를 뺀다 ('리피토정10mg(아토르바스타틴…)' → '리피토정10mg')
export const sameKey = (name) => (name ?? '').replace(/\([^)]*\)/g, '').replace(/\s+/g, '').toLowerCase()

// 약 한 줄 → 내 약 목록 등록 값. 1회 양·복용 시간은 메모로 (사용자 결정)
export function toMedication(record, date) {
  const memo = [record.amount && `1회 ${record.amount}${record.unit ?? ''}`, record.timing].filter(Boolean).join(', ')
  return {
    product_name: record.name,
    time_slots: slotsOf(record.times_per_day),
    memo: memo || null,
    dispense_date: date,
    days_total: record.days ? String(record.days) : '',
  }
}

// 복용방법 한 줄: '1회 1정 · 하루 3번 · 7일 · 식후 30분'. 읽지 못한 값은 빼고, 하나도 없으면 null
// 흐린 글자라 지운 값(unclear_fields)은 그 값만 '읽지 못했어요'로 보여 준다
// 단위를 모를 때 '혹시 이 약인가요?'에서 고른 이름이 있으면 그 이름의 제형 단위(suggestion_units)로 채운다. 취소하면 다시 비움
export function dosageText(drug, chosen) {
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

// '수정'으로 고친 칸을 분석 결과의 약에 덮어쓴다 (화면·저장·내 약 목록이 모두 고친 값을 쓰게).
// 고친 칸은 '읽지 못했어요'에서 빼고, 이름을 실제로 바꿨을 때만 '직접 고침'으로 본다(흐림·잘림 표시는 지움).
// 고친 이름으로 약 데이터를 다시 찾은 결과(check)로 확인됨·'혹시 이 약인가요?'·못 찾음 안내를 바꾼다.
// 사진에서 읽은 이름을 못 찾은 글자(not_found)도 고치면 다시 찾아, 있으면 '찾은 약'으로 올린다 (사용자 결정)
export function applyEdit(drug, edit, check) {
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
    Object.assign(out, { name, edited: true, unclear: false, truncated: false, verified: false, cancelled: null, cancelled_date: null, lookup_failed: false, not_found: false })
    const found = check?.name === name && check.status === 'done' ? check.result : null
    if (found)
      Object.assign(out, {
        verified: found.verified,
        suggestions: found.suggestions,
        suggestion_units: found.suggestion_units,
        not_found: found.not_found,
        cancelled: found.cancelled,
        cancelled_date: found.cancelled_date,
        lookup_failed: found.lookup_failed,
      })
  }
  return out
}

// 약 데이터(DB·식약처)에서 확인된 약인지: 똑같은 약이 있음·식약처에 허가가 끝난 약으로 있음·사용자가 제안을 고름.
// 글자 모양('정'으로 끝남 등)으로는 정하지 않는다 (사용자 결정). 확인된 약만 내 약 목록에 넣는다
export const isConfirmed = (drug, chosen) => Boolean(chosen || drug.verified || drug.cancelled)

// '찾은 약' 아래 안내: 잘못 읽어 못 찾은 약이 말없이 빠지지 않게 (글자 자체는 보여 주지 않음)
export const MISSING_NOTE = '봉투에 있는 약이 빠졌으면 직접 추가해 주세요.'
export const LOOKUP_FAILED_NOTE = '식약처가 답하지 않아 확인하지 못한 글자가 있어요. 잠시 뒤 다시 분석해 주세요.'

// '찾은 약' 칸에 둘지: 확인된 약 + 비슷한 약이 있어 사용자가 고를 수 있는 약. 나머지 글자는 화면에 보여 주지 않는다 (사용자 결정)
export const isFound = (drug, chosen) => isConfirmed(drug, chosen) || drug.suggestions?.length > 0

// 이름을 직접 고칠 수 있는 약: '혹시 이 약인가요?' 버튼도 없고 확인됨도 아닌 약 (사용자 결정. 복용방법은 모든 약을 고칠 수 있음)
export const canEditName = (drug) => !drug.verified && !(drug.suggestions?.length > 0)

// 상세 화면을 열 수 있는 이름: 고른 이름, 아니면 약 데이터에 똑같이 있는(확인됨) 이름. 잘린 이름·흐린 이름은 없음
export function linkName(drug, chosen) {
  if (chosen) return chosen
  return drug.verified && !drug.truncated ? drug.name : null
}
