// 쪽 나누기 컨트롤 (한 쪽에 보여줄 개수 고르기 + 쪽 이동). 내 정보(Medications) 날짜 카드·심평원 가져오기 미리보기가 같이 쓴다.
// 목록을 이미 받아 둔 상태에서 나눠 보여줄 때 쓴다. API를 다시 부르지 않는다.

// 쪽 번호 창 (1 2 … 5 6 7 … 11 12). 일곱 쪽까지는 다 보여준다
export function pageWindow(page, total) {
  if (total <= 7) return Array.from({ length: total }, (_, i) => i + 1)
  const nums = [...new Set([1, 2, page - 1, page, page + 1, total - 1, total])]
    .filter((n) => n >= 1 && n <= total)
    .sort((a, b) => a - b)
  const out = []
  nums.forEach((n, i) => {
    if (i > 0 && n - nums[i - 1] > 1) out.push('…')
    out.push(n)
  })
  return out
}

// 한 쪽에 몇 장씩 볼지 (기본 1·3·5·10). 번호 버튼보다 위에 둔다
// split이면 좁은 칸용: 숫자 줄과 '개' 줄을 위아래로 나눈 격자로 보여 준다
export function CountSelect({ perPage, onPerPage, options = [1, 3, 5, 10], label = '한 쪽에 보여줄 개수', split = false }) {
  if (split) {
    return (
      <div>
        <span className="text-sm font-bold text-slate-700">{label}</span>
        <div className="mt-1 grid gap-1" style={{ gridTemplateColumns: `repeat(${options.length}, minmax(0, 1fr))` }} role="group" aria-label={label}>
          {options.map((n) => (
            <button
              key={n} type="button" onClick={() => onPerPage(n)} aria-pressed={perPage === n}
              aria-label={`${n}개`}
              className={`flex flex-col items-center rounded-xl px-2 py-1 shadow-sm ring-1 ring-slate-200 ${perPage === n ? 'bg-emerald-500 text-white' : 'bg-white text-slate-600 hover:bg-slate-100'}`}
            >
              <span className="text-base font-extrabold leading-tight">{n}</span>
              <span className="text-[11px] font-bold leading-tight">개</span>
            </button>
          ))}
        </div>
      </div>
    )
  }
  return (
    <div className="flex items-center justify-center gap-2">
      <span className="text-xs font-bold text-slate-500">한 쪽에</span>
      <div className="flex items-center gap-1 rounded-2xl bg-white px-2 py-1 shadow-sm ring-1 ring-slate-200" role="group" aria-label={label}>
        {options.map((n) => (
          <button
            key={n} type="button" onClick={() => onPerPage(n)} aria-pressed={perPage === n}
            className={`whitespace-nowrap rounded-xl px-3 py-1.5 text-sm font-bold ${perPage === n ? 'bg-emerald-500 text-white shadow-sm' : 'text-slate-600 hover:bg-slate-100'}`}
          >
            {n}개
          </button>
        ))}
      </div>
    </div>
  )
}

// 쪽 이동 (첫·이전·번호·다음·마지막). 쪽이 하나면 안 보인다
export function PageNav({ page, totalPages, onPage }) {
  if (totalPages <= 1) return null
  const edge = 'rounded-xl bg-white px-2.5 py-1 text-sm font-bold text-slate-600 shadow-sm ring-1 ring-slate-200 hover:bg-slate-100 disabled:opacity-30'
  const num = (n) => `min-w-8 rounded-xl px-2 py-1 text-sm font-bold ${n === page ? 'bg-emerald-500 text-white shadow-sm' : 'bg-white text-slate-600 shadow-sm ring-1 ring-slate-200 hover:bg-slate-100'}`
  return (
    <div className="flex flex-wrap items-center justify-center gap-1" role="group" aria-label="쪽 이동">
      <button type="button" aria-label="첫 쪽" disabled={page <= 1} onClick={() => onPage(1)} className={edge}>«</button>
      <button type="button" aria-label="이전 쪽" disabled={page <= 1} onClick={() => onPage(page - 1)} className={edge}>‹</button>
      {pageWindow(page, totalPages).map((n, i) =>
        n === '…' ? (
          <span key={`gap${i}`} className="px-1 text-sm font-bold text-slate-400">…</span>
        ) : (
          <button key={n} type="button" aria-label={`${n}쪽`} aria-current={n === page ? 'page' : undefined} onClick={() => onPage(n)} className={num(n)}>
            {n}
          </button>
        ),
      )}
      <button type="button" aria-label="다음 쪽" disabled={page >= totalPages} onClick={() => onPage(page + 1)} className={edge}>›</button>
      <button type="button" aria-label="마지막 쪽" disabled={page >= totalPages} onClick={() => onPage(totalPages)} className={edge}>»</button>
    </div>
  )
}