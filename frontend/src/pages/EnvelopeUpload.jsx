import { useState } from 'react'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { analyzeEnvelope } from '../api'
import { buttonClass } from '../styles/classes.js'

export default function EnvelopeUpload() {
  const [file, setFile] = useState(null)
  const [state, setState] = useState({ data: null, error: null, loading: false })

  async function submit(e) {
    e.preventDefault()
    setState({ data: null, error: null, loading: true })
    try {
      setState({ data: await analyzeEnvelope(file), error: null, loading: false })
    } catch (error) {
      setState({ data: null, error, loading: false })
    }
  }

  return (
    <div className="space-y-4">
      <PageTitle feature="F05">약 봉투 사진 분석</PageTitle>
      <p className="text-sm text-slate-500">사진은 서버에 저장하지 않고, 추출한 약 이름만 보여줍니다.</p>
      <form onSubmit={submit} className="flex items-center gap-2">
        <input type="file" accept="image/*" required onChange={(e) => setFile(e.target.files[0])} className="text-sm" />
        <button className={buttonClass} disabled={!file || state.loading}>분석</button>
      </form>
      {state.loading && <Loading />}
      <ErrorMessage error={state.error} />
      {state.data && (
        <div className="rounded-lg border border-slate-200 bg-white p-4">
          <p className="mb-2 font-semibold">찾은 약 {state.data.extracted_names.length}개</p>
          <ul className="list-inside list-disc text-sm">
            {state.data.extracted_names.map((n) => <li key={n}>{n}</li>)}
          </ul>
        </div>
      )}
    </div>
  )
}
