import DrugNameLink from '../drug/DrugNameLink.jsx'

// 약 봉투 화면과 채팅 사진 카드가 같이 쓰는 약 이름 칸 (한쪽만 다르게 나오지 않게)
export function Unread() {
  return <span className="text-slate-400">읽지 못했어요</span>
}

// 식약처 허가가 끝난 약 안내: '식약처 허가가 취하된 약이에요 (2024년 2월 7일).' (사용자 결정)
function cancelledText(state, date) {
  const what = { 취하: '허가가 취하된', 취소: '허가가 취소된', 유효기간만료: '허가 유효기간이 끝난' }[state] ?? `허가 상태가 '${state}'인`
  const day = date ? ` (${date.slice(0, 4)}년 ${Number(date.slice(4, 6))}월 ${Number(date.slice(6, 8))}일)` : ''
  return `식약처 ${what} 약이에요${day}.`
}

// 약 이름 칸: 읽은 이름 + (약 데이터에 똑같은 약이 있으면) 확인됨 표시, 없으면 '혹시 이 약인가요?' 버튼.
// 고른 이름은 화면에서만 바꾸고 저장하지 않는다. 버튼 줄은 그대로 두고 고른 버튼만 색을 채우며,
// 고른 버튼을 다시 누르면 선택을 취소한다. 고르면 사진에서 읽은 글자를 아래에 작게 남긴다 (봉투와 비교하게)
// 이름에 흐린 글자가 있었던 약(unclear)은 이름 대신 '글자가 흐려서 읽을 수 없어요'를 보여 주고, 그 아래에
// 흐린 글자를 '?'로 바꾼 사진 글자(read_text)를 보여 준 뒤 제안 버튼을 둔다 — 봉투의 실제 글자와 비교해 고르게
// fullLink: 상세 창의 '크게 보기' (채팅은 숨김). verifiedText: 확인됨 문구
export default function DrugName({ drug, chosen, onChoose, drugId, check, onRecheck, fullLink, verifiedText = '약 데이터에 있어요' }) {
  if (!drug.name && !drug.unclear) return <Unread />
  // 봉투에 '...'으로 잘려 인쇄된 이름은 잘린 표시(…)를 붙여 보여 준다
  const name = drug.name && drug.truncated ? `${drug.name}…` : drug.name
  // 비교용 사진 글자: 흐린 약은 항상, 또렷한 약은 다른 이름을 골랐을 때만
  const readText = name ? (chosen ? name : null) : drug.read_text
  return (
    <div className="space-y-1">
      <p>
        {chosen || name ? (
          <DrugNameLink id={drugId} fullLink={fullLink}>{chosen ?? name}</DrugNameLink>
        ) : (
          <span className="text-amber-700">⚠ 글자가 흐려서 읽을 수 없어요</span>
        )}
        {!chosen && drug.truncated && <span className="ml-2 text-xs text-amber-700">이름이 잘려 있어요</span>}
        {chosen && <span className="ml-2 text-xs text-emerald-700">✔ 고른 이름</span>}
        {!chosen && drug.edited && <span className="ml-2 text-xs text-sky-700">✎ 직접 고침</span>}
        {!chosen && drug.verified && <span className="ml-2 text-xs text-emerald-700">✔ {verifiedText}</span>}
      </p>
      {!chosen && drug.not_found && <p className="text-xs text-slate-500">현재 허가 목록에 없는 약이에요.</p>}
      {!chosen && drug.cancelled && (
        <p className="text-xs text-amber-800">
          {cancelledText(drug.cancelled, drug.cancelled_date)} 지금 드시고 있다면 약사에게 확인해 주세요.
        </p>
      )}
      {!chosen && drug.lookup_failed && (
        <p className="text-xs text-slate-500">식약처에서 확인하지 못했어요. 잠시 뒤 다시 분석해 주세요.</p>
      )}
      {check?.status === 'loading' && <p className="text-xs text-slate-500">고친 이름으로 약 데이터에서 찾는 중…</p>}
      {check?.status === 'error' && (
        <p className="text-xs text-amber-700">
          고친 이름으로 약 데이터를 찾지 못했어요.
          <button type="button" onClick={onRecheck} className="ml-2 underline hover:text-amber-900">
            다시 찾기
          </button>
        </p>
      )}
      {readText && <p className="text-xs text-slate-500">사진에서 읽은 글자: {readText}</p>}
      {drug.suggestions?.length > 0 && (
        <div className="flex flex-wrap items-center gap-1 text-xs">
          <span className="text-slate-500">혹시 이 약인가요?</span>
          {drug.suggestions.map((name) => {
            const picked = name === chosen
            return (
              <button
                key={name}
                type="button"
                aria-pressed={picked}
                onClick={() => onChoose(picked ? null : name)}
                className={`rounded-full border border-emerald-600 px-2 py-0.5 ${
                  picked ? 'bg-emerald-600 text-white hover:bg-emerald-700' : 'text-emerald-700 hover:bg-emerald-50'
                }`}
              >
                {name}
              </button>
            )
          })}
        </div>
      )}
    </div>
  )
}
