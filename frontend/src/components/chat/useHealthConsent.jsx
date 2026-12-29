import { useState } from 'react'
import { HEALTH_INFO_CONSENT, agreeConsent, getConsent } from '../../api'
import ConsentDialog from './ConsentDialog.jsx'

// 채팅의 사진 분석 창(약 봉투·알약)이 분석 전에 받는 건강정보 동의 (질문하면 사진과 찾은 약을 대화에 남기므로).
// beforeAnalyze(): 지금 버전에 동의했으면 바로 true, 아니면 동의서 창을 띄우고 답을 기다린다
// consentDialog: 창 안에 그대로 넣는 동의서 (없으면 null). asking: 동의서가 떠 있는지 (그동안 Esc는 무시)
export function useHealthConsent() {
  // 동의서와 답을 기다리는 함수 { consent, resolve, busy }
  const [ask, setAsk] = useState(null)
  const [consentError, setConsentError] = useState(null)

  async function beforeAnalyze() {
    setConsentError(null)
    let consent
    try {
      consent = await getConsent(HEALTH_INFO_CONSENT)
    } catch (err) {
      setConsentError(err.message ?? '동의 여부를 확인하지 못했어요. 다시 시도해 주세요.')
      return false
    }
    if (consent.agreed) return true
    return new Promise((resolve) => setAsk({ consent, resolve, busy: false }))
  }

  async function agree() {
    const { consent, resolve } = ask
    setAsk((a) => ({ ...a, busy: true }))
    try {
      await agreeConsent(HEALTH_INFO_CONSENT, consent.version)
      setAsk(null)
      resolve(true)
    } catch (err) {
      setAsk(null)
      setConsentError(err.message ?? '동의를 저장하지 못했어요. 다시 시도해 주세요.')
      resolve(false)
    }
  }

  function decline() {
    ask.resolve(false)
    setAsk(null)
    setConsentError('민감정보(건강정보) 수집·이용에 동의해야 사진을 분석할 수 있어요.')
  }

  const consentDialog = ask ? <ConsentDialog consent={ask.consent} busy={ask.busy} onAgree={agree} onDecline={decline} /> : null
  return { beforeAnalyze, consentError, consentDialog, asking: Boolean(ask) }
}
