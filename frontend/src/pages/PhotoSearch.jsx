import { useSearchParams } from 'react-router-dom'
import { useHealthConsent } from '../components/chat/useHealthConsent.jsx'
import EnvelopeUpload from './EnvelopeUpload.jsx'
import PillPhoto from './PillPhoto.jsx'

// 알약·약봉투 검색: 약 봉투 사진 분석(F05)과 알약 사진으로 약 찾기를 한 화면에서 고른다.
// 고른 쪽은 주소(?kind=pill)에 남겨 새로고침·뒤로 가기에도 그대로. 처음엔 약 봉투.
// 두 화면을 늘 함께 띄워 두고 고르지 않은 쪽은 숨기기만 한다 → 버튼을 바꿔도 고른 사진·진행 중인 분석·결과가 그대로 남는다
// (분석 상태는 hooks/envelopeAnalysis·pillAnalysis에 있어 화면을 떠나도 이어진다).
const KINDS = [['envelope', '약 봉투'], ['pill', '알약']]

export default function PhotoSearch() {
  const [params, setParams] = useSearchParams()
  const kind = params.get('kind') === 'pill' ? 'pill' : 'envelope'
  // 분석한 사진을 저장하므로(analysis_photos) 분석 전에 건강정보 동의를 받는다 (사용자 결정 2026-12-29, 채팅 창과 같은 동의서)
  const { beforeAnalyze, consentError, consentDialog } = useHealthConsent()

  function choose(next) {
    if (next === kind) return
    setParams(next === 'pill' ? { kind: 'pill' } : {}, { replace: true })
  }

  return (
    <div>
      <div className="mb-5">
        <h1 className="text-2xl font-semibold tracking-tight text-slate-900">알약·약봉투 검색</h1>
        <p className="mt-1 text-sm text-slate-500">약 봉투를 찍으면 약 이름과 복용법을, 알약을 찍으면 무슨 약인지 찾아요.</p>
        <div className="mt-4 flex justify-end gap-1.5" role="radiogroup" aria-label="사진 종류">
          {KINDS.map(([key, label]) => (
            <button key={key} type="button" role="radio" aria-checked={kind === key} onClick={() => choose(key)}
              className={`rounded-full border px-3 py-1 text-[13px] transition-colors ${kind === key ? 'border-slate-300 bg-bubble font-medium text-slate-900' : 'border-slate-200 text-slate-500 hover:text-slate-800'}`}>
              {label}
            </button>
          ))}
        </div>
      </div>
      {consentError && <p className="mb-4 rounded border border-amber-200 bg-amber-50 p-3 text-sm text-amber-800">{consentError}</p>}
      <div hidden={kind !== 'envelope'}><EnvelopeUpload embedded beforeAnalyze={beforeAnalyze} /></div>
      <div hidden={kind !== 'pill'}><PillPhoto embedded beforeAnalyze={beforeAnalyze} /></div>
      {consentDialog}
    </div>
  )
}
