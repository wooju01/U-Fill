// 약국 화면에서 같이 쓰는 글자 모양

export const STATUS = {
  open: { label: '영업 중', badge: 'bg-emerald-100 text-emerald-800', pin: '#059669' },
  before: { label: '영업 전', badge: 'bg-amber-100 text-amber-800', pin: '#d97706' },
  closed: { label: '영업 종료', badge: 'bg-slate-200 text-slate-600', pin: '#64748b' },
  unknown: { label: '전화 확인', badge: 'bg-slate-100 text-slate-500', pin: '#64748b' },
}

export const DAY_LABELS = { 1: '월', 2: '화', 3: '수', 4: '목', 5: '금', 6: '토', 7: '일', 8: '공휴일' }

export const distanceText = (m) => (m < 1000 ? `${m}m` : `${(m / 1000).toFixed(1)}km`)

// '2500'처럼 24시를 넘기거나 닫는 시각이 더 이르면 '다음 날 01:00'
export function hoursText(open, close) {
  if (!open || !close) return ''
  if (open === '0000' && close === '2400') return '24시간'
  const clock = (t) => `${t.slice(0, 2)}:${t.slice(2)}`
  const hour = Number(close.slice(0, 2))
  if (hour > 24 || (hour === 24 && close !== '2400')) {
    return `${clock(open)} ~ 다음 날 ${String(hour - 24).padStart(2, '0')}:${close.slice(2)}`
  }
  return `${clock(open)} ~ ${close < open ? '다음 날 ' : ''}${clock(close)}`
}
