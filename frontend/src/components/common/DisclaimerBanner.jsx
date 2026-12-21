import { DISCLAIMER } from '../../constants/disclaimer.js'

// 모든 화면 상단에 붙는 안내 문구 (휴대폰에서는 글씨를 작게)
export default function DisclaimerBanner() {
  return (
    <div role="note" className="border-b border-amber-200 bg-amber-50 px-3 py-1.5 text-center text-xs text-amber-900 md:px-4 md:py-2 md:text-sm">
      ⚠️ {DISCLAIMER}
    </div>
  )
}
