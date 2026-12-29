import { useEffect, useRef } from 'react'
import { usePillAnalysis } from '../../hooks/pillAnalysis.js'
import { useDraggable } from '../../hooks/useDraggable.js'
import PillPhoto from '../../pages/PillPhoto.jsx'
import { useHealthConsent } from './useHealthConsent.jsx'

// AI 채팅의 알약 사진 (사용자 결정 2026-12-29): 알약 사진 화면(pages/PillPhoto)을 이 창 안에 그대로 띄운다 — 약 봉투 창(EnvelopeModal)과 같은 방식.
// 분석 상태는 알약 사진 메뉴와 같은 hooks/pillAnalysis라, 창을 닫아도 분석은 계속되고 다시 열면(메뉴에서도) 그대로 보인다.
// 창 안은 왼쪽 사진(분석 전엔 모양 고르기, 분석 뒤엔 분석한 사진) / 오른쪽 결과. 창이 좁으면(휴대폰·대화 목록 때문에 채팅 칸이 좁을 때) 위·아래로 쌓는다.
// 분석 전에 건강정보 동의를 받는다. 후보 하나를 골라 '이 약으로 질문하기'를 누르면 onAsk. 내 약 목록에 추가는 없다 (복용방법이 없어서)
// 창은 제목 줄을 끌어 옮기고 ✕·Esc로 닫는다. 바깥을 눌러도 닫지 않는다. 채팅 화면 영역(부모의 relative) 안에만 뜬다
export default function PillModal({ onClose, onAsk }) {
  const { boxProps, handleProps } = useDraggable()
  const { front, look, imprint, found, step } = usePillAnalysis()
  // 사진을 고르기 전에는 좁게, 사진·결과가 생기면 사진과 결과가 나란히 들어갈 만큼 넓힌다 (약 봉투 창과 같음)
  const wide = Boolean(front.file || look || imprint || found || step)
  const { beforeAnalyze, consentError, consentDialog, asking } = useHealthConsent()
  const closeRef = useRef(onClose)
  closeRef.current = onClose

  useEffect(() => {
    const onKey = (e) => e.key === 'Escape' && !asking && closeRef.current()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [asking])

  return (
    <div className="absolute inset-0 z-40 flex items-center justify-center bg-black/30 p-2 sm:p-4">
      <div
        role="dialog"
        aria-modal="true"
        aria-label="알약 사진 분석"
        className={`flex max-h-full w-full flex-col rounded-xl bg-slate-50 shadow-xl transition-[max-width] duration-200 ${wide ? 'max-w-5xl' : 'max-w-xl'}`}
        {...boxProps}
      >
        <div className="flex items-center justify-between gap-3 rounded-t-xl border-b border-slate-200 bg-white px-5 py-3" {...handleProps}>
          <p className="text-lg font-bold text-slate-900">알약 사진 분석</p>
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
          <PillPhoto inModal onAsk={onAsk} beforeAnalyze={beforeAnalyze} />
        </div>
      </div>
      {consentDialog}
    </div>
  )
}
