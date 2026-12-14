// 민감정보(건강정보) 동의서 창. 사진을 처음 분석하기 전에 띄운다 (동의 전에는 사진을 읽지 않음)
// 제목·전문은 서버가 준 것(GET /api/v1/consents/health_info) 그대로 보여 준다
export default function ConsentDialog({ consent, busy, onAgree, onDecline }) {
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4" role="dialog" aria-modal="true" aria-label={consent.title}>
      <div className="max-h-[85vh] w-full max-w-lg overflow-y-auto rounded-xl bg-white p-5">
        <h2 className="text-base font-bold text-slate-800">{consent.title}</h2>
        <p className="mt-1 text-xs text-slate-500">약 봉투 사진에는 이름·병원·병명 같은 건강정보가 있어 동의해야 분석할 수 있어요.</p>
        <p className="mt-3 whitespace-pre-line text-sm text-slate-700">{consent.text}</p>
        <div className="mt-4 flex gap-2">
          <button
            type="button"
            disabled={busy}
            onClick={onAgree}
            className="rounded-lg bg-emerald-600 px-4 py-2 text-sm font-medium text-white hover:bg-emerald-700 disabled:opacity-50"
          >
            동의하고 분석하기
          </button>
          <button type="button" disabled={busy} onClick={onDecline} className="rounded-lg px-3 py-2 text-sm text-slate-500 hover:bg-slate-100">
            동의 안 함
          </button>
        </div>
      </div>
    </div>
  )
}
