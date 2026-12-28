// 페이지 이동 (결과를 이미 받아 둔 목록을 나눠 보여줄 때. 페이지를 넘겨도 API를 부르지 않는다)
// 처음 · 이전 · 숫자 · 다음 · 끝. 숫자는 둥근 버튼, 현재 페이지는 연회색 동그라미
export default function Pagination({ page, total, pageSize, onChange }) {
  const pages = Math.ceil(total / pageSize)
  if (pages <= 1) return null
  // 현재 페이지 앞뒤로 최대 10개 번호만 보여준다
  const start = Math.max(1, Math.min(page - 4, pages - 9))
  const numbers = Array.from({ length: Math.min(10, pages) }, (_, i) => start + i)
  const move = 'px-1.5 py-1 text-sm text-slate-600 hover:text-emerald-700 disabled:cursor-default disabled:text-slate-300'
  return (
    <nav className="mt-4 flex flex-wrap items-center justify-center gap-1" aria-label="페이지">
      <button className={move} disabled={page <= 1} onClick={() => onChange(1)}>처음</button>
      <button className={move} disabled={page <= 1} onClick={() => onChange(page - 1)}>이전</button>
      {numbers.map((n) => (
        <button key={n} onClick={() => onChange(n)} aria-current={n === page ? 'page' : undefined}
          className={`h-8 min-w-8 rounded-full px-2 text-sm transition-colors ${n === page ? 'bg-bubble font-semibold text-slate-900' : 'text-slate-500 hover:bg-bubble hover:text-slate-900'}`}>
          {n}
        </button>
      ))}
      <button className={move} disabled={page >= pages} onClick={() => onChange(page + 1)}>다음</button>
      <button className={move} disabled={page >= pages} onClick={() => onChange(pages)}>끝</button>
    </nav>
  )
}
