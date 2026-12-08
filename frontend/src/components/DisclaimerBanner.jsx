// 모든 화면 상단에 붙는 "의학적 조언이 아닌 정보 제공" 안내 문구
export const DISCLAIMER =
  '이 정보는 의학적 조언이 아닌 일반 정보 제공 목적입니다. 약의 복용·중단·변경은 반드시 의사 또는 약사와 상담하세요.'

export default function DisclaimerBanner() {
  return (
    <div role="note" className="border-b border-amber-200 bg-amber-50 px-4 py-2 text-center text-sm text-amber-900">
      ⚠️ {DISCLAIMER}
    </div>
  )
}
