import { DISCLAIMER } from '../../constants/disclaimer.js'

// 모든 화면 상단에 붙는 안내 문구
export default function DisclaimerBanner() {
  return (
    <div role="note" className="border-b border-amber-200 bg-amber-50 px-4 py-2 text-center text-sm text-amber-900">
      ⚠️ {DISCLAIMER}
    </div>
  )
}
