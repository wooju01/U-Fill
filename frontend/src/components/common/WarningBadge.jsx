// 경고 종류별 배지 (병용금기·효능군 중복 등)
const STYLES = {
  danger: 'bg-red-100 text-red-800',
  warning: 'bg-amber-100 text-amber-800',
  info: 'bg-sky-100 text-sky-800',
}

export default function WarningBadge({ level = 'warning', children }) {
  return <span className={`inline-block rounded px-2 py-0.5 text-xs font-medium ${STYLES[level]}`}>{children}</span>
}
