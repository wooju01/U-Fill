import { useState } from 'react'
import DrugDetailModal from './DrugDetailModal.jsx'

// 약 이름: 약 번호를 알면 누를 때 상세 정보를 화면 가운데 창으로 띄운다 (사용자 결정: 화면은 그대로 두고 창으로).
// 마우스를 올리면 밑줄. 창 안의 '크게 보기'로 상세 화면을 새 탭에서 열 수 있다
export default function DrugNameLink({ id, children, fullLink = true }) {
  const [open, setOpen] = useState(false)
  if (!id) return children
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        title="약 상세 정보 보기"
        className="text-left hover:text-emerald-700 hover:underline"
      >
        {children}
      </button>
      {open && <DrugDetailModal id={id} fullLink={fullLink} onClose={() => setOpen(false)} />}
    </>
  )
}
