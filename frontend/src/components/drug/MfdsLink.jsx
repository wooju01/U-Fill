import { mfdsDetailUrl } from '../../constants/drugs.js'

// 식약처 의약품안전나라의 그 약 페이지를 새 창으로 연다. 품목기준코드가 있는 사람 약이 아니면 보이지 않는다
export default function MfdsLink({ item }) {
  const url = mfdsDetailUrl(item)
  if (!url) return null
  return (
    <a href={url} target="_blank" rel="noopener noreferrer" className="text-sm text-emerald-700 hover:underline">
      식약처에서 자세히 보기 ↗
    </a>
  )
}
