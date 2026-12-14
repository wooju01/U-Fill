// 약 봉투 분석 결과의 '수정' 칸 검사·단위 목록과 '내 약 목록에 추가' 값 만들기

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
