// 로딩·오류 표시. 오류에는 request_id를 함께 보여준다.
export function Loading() {
  return <p className="text-sm text-slate-500">불러오는 중…</p>
}

export function ErrorMessage({ error }) {
  if (!error) return null
  return (
    <p className="rounded bg-red-50 p-3 text-sm text-red-700">
      {error.message} {error.code && <span className="text-red-400">({error.code})</span>}
      {error.requestId && <span className="block text-xs text-red-400">request_id: {error.requestId}</span>}
    </p>
  )
}

export function PageTitle({ children, feature }) {
  return (
    <h1 className="mb-4 text-xl font-bold text-slate-900">
      {children} {feature && <span className="text-sm font-normal text-slate-400">{feature}</span>}
    </h1>
  )
}
