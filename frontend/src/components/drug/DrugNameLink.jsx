import { useState } from 'react'
import DrugDetailModal from './DrugDetailModal.jsx'

// 약 이름: 약 번호를 알면 누를 때 상세 정보를 화면 가운데 창으로 띄운다 (사용자 결정: 화면은 그대로 두고 창으로).
// 마우스를 올리면 밑줄
export default function DrugNameLink({ id, children }) {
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
      {open && <DrugDetailModal id={id} onClose={() => setOpen(false)} />}
    </>
  )
}
