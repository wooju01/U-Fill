import { useState } from 'react'
import { useDraggable } from '../../hooks/useDraggable.js'

// 민감정보(건강정보) 동의서 창. 사진을 처음 분석하기 전에 띄운다 (동의 전에는 사진을 읽지 않음)
// 제목·전문은 서버가 준 것(GET /api/v1/consents/health_info) 그대로 보여 준다:
// intro는 크게, text는 '전체 전문 보기'로 접었다 펴고, caution_text(주의점)는 빨간 박스로 강조한다.
// 동의 버튼은 처음부터 누를 수 있고(항목만 읽으면 자동 체크), '동의하고 계속하기'를 눌러야 전송된다.
export default function ConsentDialog({ consent, busy, onAgree, onDecline }) {
  const { boxProps, handleProps } = useDraggable() // 제목 줄을 끌어 창을 옮김 (사용자 요청)
  const [textOpen, setTextOpen] = useState(false)

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4" role="dialog" aria-modal="true" aria-label={consent.title}>
      <div className="flex max-h-[85vh] w-full max-w-lg flex-col overflow-hidden rounded-xl bg-white shadow-xl" {...boxProps}>
        {/* 상단: 제목 + 크게 띄우는 요약 */}
        <header className="border-b border-slate-100 px-6 py-4" {...handleProps}>
          <h2 className="text-lg font-bold text-slate-800">{consent.title}</h2>
          {consent.intro && (
            <p className="mt-2 rounded-lg bg-emerald-50 px-3 py-2.5 text-sm leading-relaxed font-medium text-emerald-900">
              {consent.intro}
            </p>
          )}
        </header>

        {/* 본문: 접는 전문 + 빨간 주의점 */}
        <div className="flex-1 overflow-y-auto px-6 py-4">
          <button
            type="button"
            onClick={() => setTextOpen((v) => !v)}
            aria-expanded={textOpen}
            className="flex w-full items-center justify-between rounded-lg border border-slate-200 bg-slate-50 px-3 py-2.5 text-sm font-medium text-slate-700 hover:bg-slate-100"
          >
            <span>전체 전문 보기</span>
            <svg viewBox="0 0 20 20" className={`h-4 w-4 shrink-0 text-slate-500 transition-transform ${textOpen ? 'rotate-180' : ''}`} aria-hidden="true">
              <path fill="currentColor" d="M5.23 7.05a.75.75 0 0 1 1.06 0L10 9.3l3.7-2.25a.75.75 0 1 1 1.06 1.06l-4.23 2.87a.75.75 0 0 1-.78 0L4.94 8.11a.75.75 0 0 1 0-1.06Z" transform="translate(0 -2)" />
            </svg>
          </button>
          {textOpen && (
            <div className="mt-3 whitespace-pre-line rounded-lg border border-slate-100 bg-white px-4 py-3 text-sm leading-relaxed text-slate-700">
              {consent.text}
            </div>
          )}

          {(consent.caution_key || consent.caution_text) && (
            <section className="mt-4 rounded-lg border border-red-200 bg-red-50 px-4 py-3" aria-label={consent.caution_key || '주의점'}>
              {consent.caution_key && <h3 className="text-sm font-bold text-red-700">⚠️ {consent.caution_key}</h3>}
              {consent.caution_text && (
                <p className="mt-1 whitespace-pre-line text-sm leading-relaxed font-semibold text-red-600">{consent.caution_text}</p>
              )}
            </section>
          )}
        </div>

        {/* 하단 고정 버튼 */}
        <footer className="border-t border-slate-100 px-6 py-4">
          <button
            type="button"
            disabled={busy}
            onClick={onAgree}
            className="w-full rounded-lg bg-emerald-600 py-2.5 text-sm font-semibold text-white hover:bg-emerald-700 disabled:opacity-60"
          >
            {busy ? '동의 처리 중…' : '동의하고 계속하기'}
          </button>
          <button type="button" disabled={busy} onClick={onDecline} className="mt-2 w-full rounded-lg py-1.5 text-sm font-medium text-slate-500 hover:bg-slate-100">
            동의 안 함
          </button>
        </footer>
      </div>
    </div>
  )
}
