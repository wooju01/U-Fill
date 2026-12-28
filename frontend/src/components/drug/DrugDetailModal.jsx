import { useEffect } from 'react'
import { createPortal } from 'react-dom'
import { getDrug } from '../../api'
import { ROUTES } from '../../constants/routes.js'
import { narcoticLabel } from '../../constants/drugs.js'
import { useApi } from '../../hooks/useApi.js'
import { useDraggable } from '../../hooks/useDraggable.js'
import { ErrorMessage, Loading } from '../common/Status.jsx'
import ComboTaboos from './ComboTaboos.jsx'
import MfdsLink from './MfdsLink.jsx'

// 사람 약 상세 정보를 화면 가운데 창으로 보여 준다 (사용자 결정: 약 봉투 화면은 그대로 두고 창으로).
// 항목(효능·사용법·주의사항 등) + 병용금기, 맨 아래 '크게 보기'는 상세 화면을 새 탭으로 연다.
// 닫기: ✕ 버튼·Esc·창 바깥 누르기. fullLink=false면 '크게 보기'를 숨긴다 (AI 채팅은 창으로만 보여 줌 — 사용자 결정)
export default function DrugDetailModal({ id, onClose, fullLink = true }) {
  const drug = useApi(() => getDrug('human', id), [id])
  const item = drug.data?.item
  const { boxProps, handleProps, backdropProps } = useDraggable() // 제목 줄을 끌어 창을 옮김 (사용자 요청)

  useEffect(() => {
    const onKey = (e) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', onKey)
    // 창이 열린 동안 뒤 화면은 스크롤되지 않게
    const overflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    return () => {
      window.removeEventListener('keydown', onKey)
      document.body.style.overflow = overflow
    }
  }, [onClose])

  return createPortal(
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4" {...backdropProps(onClose)}>
      <div
        role="dialog"
        aria-modal="true"
        aria-label={item?.product_name ?? '약 상세 정보'}
        className="flex max-h-[85vh] w-full max-w-2xl flex-col rounded-lg bg-slate-50 shadow-xl"
        {...boxProps}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-start justify-between gap-3 rounded-t-lg border-b border-slate-200 bg-white px-5 py-3" {...handleProps}>
          <div className="min-w-0">
            <p className="text-lg font-bold text-slate-900">{item?.product_name ?? '약 상세 정보'}</p>
            {item && (
              <p className="text-xs text-slate-500">
                {item.etc_otc}
                {narcoticLabel(item.narcotic_kind) && (
                  <>
                    {item.etc_otc && ' · '}
                    <span className="font-semibold text-red-600">{narcoticLabel(item.narcotic_kind)}</span>
                  </>
                )}
                {(item.etc_otc || narcoticLabel(item.narcotic_kind)) && ' · '}
                {[item.company_name, item.efficacy_group, item.item_code && `품목기준코드 ${item.item_code}`].filter(Boolean).join(' · ')}
                {item.ingredients.length > 0 && ` · 성분 ${item.ingredients.join(', ')}`}
              </p>
            )}
            <MfdsLink item={item} />
          </div>
          <button type="button" onClick={onClose} aria-label="닫기" className="rounded px-2 py-1 text-slate-500 hover:bg-slate-100">
            ✕
          </button>
        </div>

        <div className="space-y-3 overflow-y-auto px-5 py-4">
          {drug.loading && <Loading />}
          <ErrorMessage error={drug.error} />
          {item && (
            <>
              {item.image_url && <img src={item.image_url} alt={item.product_name} className="h-28 rounded" />}
              <dl className="space-y-3">
                {item.sections.map((s, i) => (
                  <div key={`${s.section_type}-${i}`} className="rounded-lg border border-slate-200 bg-white p-4">
                    <dt className="font-semibold">{s.section_type}</dt>
                    <dd className="mt-1 whitespace-pre-line text-sm text-slate-700">{s.body}</dd>
                    <dd className="mt-1 text-xs text-slate-400">출처: {s.source}</dd>
                  </div>
                ))}
              </dl>
              <ComboTaboos id={id} />
            </>
          )}
        </div>

        <div className="flex items-center justify-between gap-2 border-t border-slate-200 bg-white px-5 py-3 text-sm">
          {fullLink ? (
            <a
              href={ROUTES.drugDetail('human', id)}
              target="_blank"
              rel="noopener noreferrer"
              className="text-emerald-700 hover:underline"
            >
              크게 보기 ↗
            </a>
          ) : (
            <span />
          )}
          <button type="button" onClick={onClose} className="rounded border border-slate-300 px-3 py-1.5 text-slate-600 hover:bg-slate-50">
            닫기
          </button>
        </div>
      </div>
    </div>,
    document.body,
  )
}
