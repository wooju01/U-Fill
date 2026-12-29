import { dosageText } from '../envelope/drugFields.js'

// 채팅 말풍선의 '사진에서 찾은 약' (사용자 결정 (다), 2026-12-28): 약 봉투 창에서 끝난 분석 결과의 요점만 읽기 전용으로 보여 준다.
// 고치기·'혹시 이 약인가요?'·내 약 목록에 추가는 약 봉투 창에서만 한다.
// 예전 채팅 사진 카드(2026-12-28 전)도 같은 모양으로 보여 준다 — 그 카드는 확인 안 된 글자도 담고 있어 '확인 안 됨'을 붙인다
export default function PhotoSummary({ photo }) {
  // 알약 창(2026-12-29)에서 남긴 카드: 사진으로 찾은 후보 중 사용자가 고른 약 하나
  if (photo.source === 'pill_modal') return <PillSummary photo={photo} />
  const modal = photo.source === 'envelope_modal'
  const drugs = (photo.drugs ?? [])
    .map((d) => ({ ...d, label: d.name ?? d.ask_name ?? d.text, unsure: !modal && !d.confirmed }))
    .filter((d) => d.label)
  const date = photo.dispense_date
  return (
    <div className="space-y-2">
      <p className="text-sm font-semibold text-slate-800">
        📄 약 봉투 사진에서 찾은 약 {drugs.length}개
        {date && <span className="ml-2 font-normal text-slate-500">조제일자 {date.slice(0, 4)}-{date.slice(4, 6)}-{date.slice(6, 8)}</span>}
      </p>
      {drugs.length > 0 ? (
        <ul className="space-y-1 text-sm">
          {drugs.map((d, i) => (
            <li key={i} className="flex flex-wrap items-baseline gap-x-2">
              <span className="font-medium text-slate-900">{d.label}</span>
              {d.unsure && <span className="text-xs text-amber-700">확인 안 됨</span>}
              {dosageText(d, null) && <span className="text-slate-500">{dosageText(d, null)}</span>}
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-sm text-slate-500">사진에서 찾은 약이 없어요.</p>
      )}
      <p className="text-xs text-slate-400">사진에서 읽은 내용이라 틀릴 수 있어요. 봉투와 꼭 비교해 보세요.</p>
    </div>
  )
}

function PillSummary({ photo }) {
  const drug = photo.drugs?.[0]
  return (
    <div className="space-y-2">
      <p className="text-sm font-semibold text-slate-800">💊 알약 사진에서 고른 약</p>
      {drug ? (
        <p className="flex flex-wrap items-baseline gap-x-2 text-sm">
          <span className="font-medium text-slate-900">{drug.name}</span>
          {drug.imprint && <span className="text-slate-500">각인 {drug.imprint}</span>}
        </p>
      ) : (
        <p className="text-sm text-slate-500">고른 약이 없어요.</p>
      )}
      <p className="text-xs text-slate-400">사진으로 찾은 후보예요. 같은 약인지 꼭 약사에게 확인하세요.</p>
    </div>
  )
}
