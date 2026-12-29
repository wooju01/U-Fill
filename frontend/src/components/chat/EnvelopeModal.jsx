import { useEffect, useRef } from 'react'
import { useEnvelopeAnalysis } from '../../hooks/envelopeAnalysis.js'
import { useDraggable } from '../../hooks/useDraggable.js'
import EnvelopeUpload from '../../pages/EnvelopeUpload.jsx'
import { useHealthConsent } from './useHealthConsent.jsx'

// AI 채팅의 약 봉투·처방전 사진 (사용자 결정 2026-12-28): 약 봉투 사진 분석 화면을 이 창 안에 그대로 띄운다.
// 분석 상태는 약 봉투 화면과 같은 hooks/envelopeAnalysis라, 창을 닫아도 분석은 계속되고 다시 열면 그대로 보인다.
// 분석 전에 건강정보 동의를 받는다 (질문하면 사진과 찾은 약 목록을 대화에 남기므로). '이 약으로 질문하기'를 누르면 onAsk
// 창은 제목 줄을 끌어 옮기고 ✕·Esc로 닫는다. 바깥을 눌러도 닫지 않는다 (분석 결과를 고치다 실수로 닫히지 않게)
// 화면 전체가 아니라 채팅 화면 영역(부모의 relative) 안에만 뜬다 — 왼쪽 대화 목록은 가리지 않고 그대로 누를 수 있다 (사용자 결정).
// 다른 대화로 옮긴 뒤 '이 약으로 질문하기'를 누르면 그때 열려 있는 대화에 남는다
export default function EnvelopeModal({ onClose, onAsk }) {
  const { boxProps, handleProps } = useDraggable()
  // 사진을 고르기 전에는 사진 고르기 줄만 있어 좁게, 사진·결과가 생기면 결과와 사진이 나란히 들어갈 만큼 넓힌다 (사용자 요청)
  const { data, photoUrl, loading } = useEnvelopeAnalysis()
  const wide = Boolean(data || photoUrl || loading)
  const { beforeAnalyze, consentError, consentDialog, asking } = useHealthConsent()
  const closeRef = useRef(onClose)
  closeRef.current = onClose

  useEffect(() => {
    // 동의서 창이 떠 있으면 Esc는 그 창 몫이 아니라 무시 (동의서는 버튼으로만 닫음)
    const onKey = (e) => e.key === 'Escape' && !asking && closeRef.current()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [asking])

  return (
    <div className="absolute inset-0 z-40 flex items-center justify-center bg-black/30 p-2 sm:p-4">
      <div
        role="dialog"
        aria-modal="true"
        aria-label="약 봉투·처방전 사진 분석"
        className={`flex max-h-full w-full flex-col rounded-xl bg-slate-50 shadow-xl transition-[max-width] duration-200 ${wide ? 'max-w-5xl' : 'max-w-xl'}`}
        {...boxProps}
      >
        <div className="flex items-center justify-between gap-3 rounded-t-xl border-b border-slate-200 bg-white px-5 py-3" {...handleProps}>
          <p className="text-lg font-bold text-slate-900">약 봉투·처방전 사진 분석</p>
          <button
            type="button"
            onClick={onClose}
            aria-label="닫기"
            className="h-8 w-8 shrink-0 rounded-full text-slate-500 hover:bg-slate-100 hover:text-slate-700"
          >
            ✕
          </button>
        </div>
        <div className="overflow-y-auto p-4 sm:p-5">
          {consentError && <p className="mb-3 rounded border border-amber-200 bg-amber-50 p-3 text-sm text-amber-800">{consentError}</p>}
          <EnvelopeUpload inModal onAsk={onAsk} beforeAnalyze={beforeAnalyze} />
        </div>
      </div>
      {consentDialog}
    </div>
  )
}
