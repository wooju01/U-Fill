import { DISCLAIMER } from '../../constants/disclaimer.js'

// 모든 화면 위에 붙는 안내 문구 — 어두운 화면에서는 눈에 거슬리지 않게 얇고 흐리게 (내용은 그대로)
export default function DisclaimerBanner() {
  return (
    <div role="note" className="border-b border-slate-200 bg-page px-3 py-1.5 text-center text-[11px] text-slate-500 md:text-xs">
      ⚠️ {DISCLAIMER}
    </div>
  )
}
