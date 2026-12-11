import { useEffect, useRef, useState } from 'react'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import { analyzeEnvelopeStream } from '../api'
import { buttonClass } from '../styles/classes.js'

// 복용방법 한 줄: '1회 1정 · 하루 3번 · 7일 · 식후 30분'. 읽지 못한 값은 빼고, 하나도 없으면 null
// 흐린 글자라 지운 값(unclear_fields)은 그 값만 '읽지 못했어요'로 보여 준다
// 단위를 모를 때 '혹시 이 약인가요?'에서 고른 이름이 있으면 그 이름의 제형 단위(suggestion_units)로 채운다. 취소하면 다시 비움
function dosageText(drug, chosen) {
  const unclear = drug.unclear_fields ?? []
  const parts = []
  const unit = drug.unit ?? (chosen ? drug.suggestion_units?.[chosen] : null) ?? ''
  if (drug.amount) parts.push(`1회 ${drug.amount}${unit}`)
  else if (unclear.includes('amount')) parts.push('1회 양 읽지 못했어요')
  if (drug.times_per_day) parts.push(`하루 ${drug.times_per_day}번`)
  else if (unclear.includes('times_per_day')) parts.push('하루 횟수 읽지 못했어요')
  if (drug.days) parts.push(`${drug.days}일`)
  else if (unclear.includes('days')) parts.push('일수 읽지 못했어요')
  if (drug.timing) parts.push(drug.timing)
  return parts.length ? parts.join(' · ') : null
}

function Unread() {
  return <span className="text-slate-400">읽지 못했어요</span>
}

// 약 이름 칸: 읽은 이름 + (약 데이터에 똑같은 약이 있으면) 확인됨 표시, 없으면 '혹시 이 약인가요?' 버튼.
// 고른 이름은 화면에서만 바꾸고 저장하지 않는다. 버튼 줄은 그대로 두고 고른 버튼만 색을 채우며,
// 고른 버튼을 다시 누르면 선택을 취소한다. 고르면 사진에서 읽은 글자를 아래에 작게 남긴다 (봉투와 비교하게)
// 이름에 흐린 글자가 있었던 약(unclear)은 이름 대신 '글자가 흐려서 읽을 수 없어요'를 보여 주고, 그 아래에
// 흐린 글자를 '?'로 바꾼 사진 글자(read_text)를 보여 준 뒤 제안 버튼을 둔다 — 봉투의 실제 글자와 비교해 고르게
function DrugName({ drug, chosen, onChoose }) {
  if (!drug.name && !drug.unclear) return <Unread />
  // 봉투에 '...'으로 잘려 인쇄된 이름은 잘린 표시(…)를 붙여 보여 준다
  const name = drug.name && drug.truncated ? `${drug.name}…` : drug.name
  // 비교용 사진 글자: 흐린 약은 항상, 또렷한 약은 다른 이름을 골랐을 때만
  const readText = name ? (chosen ? name : null) : drug.read_text
  return (
    <div className="space-y-1">
      <p>
        {chosen ?? name ?? <span className="text-amber-700">⚠ 글자가 흐려서 읽을 수 없어요</span>}
        {!chosen && drug.truncated && <span className="ml-2 text-xs text-amber-700">이름이 잘려 있어요</span>}
        {chosen && <span className="ml-2 text-xs text-emerald-700">✔ 고른 이름</span>}
        {!chosen && drug.verified && <span className="ml-2 text-xs text-emerald-700">✔ 약 데이터에 있어요</span>}
        {!chosen && drug.not_found && <span className="ml-2 text-xs text-slate-500">약 데이터에서 찾지 못했어요</span>}
      </p>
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

// 읽은 글자 한 줄: 흐린 글자(marks의 위치)만 노란 배경으로 칠한다. 글자는 바꾸지 않는다
function MarkedLine({ line, marks }) {
  const marked = new Set(marks)
  const pieces = []
  for (let i = 0; i < line.length; i++) {
    const isMarked = marked.has(i)
    const last = pieces[pieces.length - 1]
    if (last && last.marked === isMarked) last.text += line[i]
    else pieces.push({ text: line[i], marked: isMarked })
  }
  return (
    <span className="block">
      {pieces.map((p, i) =>
        p.marked ? (
          <mark key={i} className="rounded-sm bg-yellow-200 text-slate-700">
            {p.text}
          </mark>
        ) : (
          <span key={i}>{p.text}</span>
        ),
      )}
    </span>
  )
}

// 분석 단계 (서버가 보내는 step 값과 같은 순서)
const STEPS = [
  ['prepare', '사진 준비'],
  ['read', '글자 읽기'],
  ['match', '약 데이터 찾기'],
  ['finish', '정리'],
]

// 진행 상황: 끝난 단계는 ✔, 지금 단계는 ⏳와 자세한 상황, 남은 단계는 흐리게.
// 글자 읽기는 첫 줄이 나오기 전(사진을 살펴보는 20~30초)에는 지난 초를, 그다음은 읽은 줄 수를 보여 준다 (사용자 결정).
// 읽은 글자 내용은 개인정보가 있어 다 끝나기 전에는 보여 주지 않는다
function Progress({ step, lines }) {
  const [seconds, setSeconds] = useState(0)
  const looking = step === 'read' && !lines
  useEffect(() => {
    if (!looking) return
    setSeconds(0)
    const timer = setInterval(() => setSeconds((n) => n + 1), 1000)
    return () => clearInterval(timer)
  }, [looking])
  const current = STEPS.findIndex(([key]) => key === step)
  return (
    <ol className="space-y-1 rounded-lg border border-slate-200 bg-white p-4 text-sm" aria-live="polite">
      {STEPS.map(([key, label], i) => {
        const done = i < current
        const now = i === current
        let detail = null
        if (now && key === 'read') detail = lines ? `${lines}줄 읽었어요` : `사진을 살펴보는 중… ${seconds}초`
        return (
          <li key={key} className={done ? 'text-emerald-700' : now ? 'font-medium text-slate-800' : 'text-slate-400'}>
            <span className="inline-block w-5">{done ? '✔' : now ? '⏳' : '·'}</span>
            {label}
            {detail && <span className="ml-2 text-slate-500">{detail}</span>}
          </li>
        )
      })}
    </ol>
  )
}

export default function EnvelopeUpload() {
  const [file, setFile] = useState(null)
  // '사진 업로드' 버튼이 '파일 선택' 칸의 사진 고르는 창을 연다
  const fileInput = useRef(null)
  const [state, setState] = useState({ data: null, error: null, loading: false })
  // 줄 번호 → 사용자가 '혹시 이 약인가요?'에서 고른 이름
  const [chosen, setChosen] = useState({})
  // 분석 진행 상황 (지금 단계, 읽은 줄 수)
  const [progress, setProgress] = useState({ step: 'prepare', lines: 0 })

  async function submit(e) {
    e.preventDefault()
    setState({ data: null, error: null, loading: true })
    setChosen({})
    setProgress({ step: 'prepare', lines: 0 })
    const onProgress = (event) =>
      setProgress((p) => (event.type === 'lines' ? { ...p, lines: event.count } : { ...p, step: event.step }))
    try {
      setState({ data: await analyzeEnvelopeStream(file, onProgress), error: null, loading: false })
    } catch (error) {
      setState({ data: null, error, loading: false })
    }
  }

  const drugs = state.data?.drugs ?? []

  return (
    <div className="space-y-4">
      <PageTitle>약 봉투 사진 분석</PageTitle>
      <p className="text-sm text-slate-500">사진은 서버에 저장하지 않고, 약 이름과 복용방법만 보여줍니다.</p>
      <form onSubmit={submit} className="flex items-center gap-2">
        <input ref={fileInput} type="file" accept="image/*" required onChange={(e) => setFile(e.target.files[0])} className="text-sm" />
        <button
          type="button"
          onClick={() => fileInput.current?.click()}
          disabled={state.loading}
          className="rounded border border-emerald-600 bg-white px-4 py-2 text-sm font-medium text-emerald-700 hover:bg-emerald-50 disabled:opacity-50"
        >
          사진 업로드
        </button>
        <button className={buttonClass} disabled={!file || state.loading}>분석</button>
      </form>
      {state.loading && <Progress step={progress.step} lines={progress.lines} />}
      <ErrorMessage error={state.error} />
      {state.data && (
        <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
          <p className="font-semibold">찾은 약 {drugs.length}개</p>
          {drugs.length > 0 ? (
            <table className="w-full text-sm">
              <thead>
                <tr className="border-b border-slate-200 text-left text-slate-500">
                  <th className="py-2 pr-4 font-medium">약 이름</th>
                  <th className="py-2 font-medium">복용방법</th>
                </tr>
              </thead>
              <tbody>
                {drugs.map((drug, i) => (
                  <tr key={i} className="border-b border-slate-100 last:border-0">
                    <td className="py-2 pr-4">
                      <DrugName drug={drug} chosen={chosen[i]} onChoose={(name) => setChosen((c) => ({ ...c, [i]: name }))} />
                    </td>
                    <td className="py-2">{dosageText(drug, chosen[i]) ?? <Unread />}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <p className="text-sm text-slate-500">사진에서 약 이름이나 복용방법을 찾지 못했어요. 봉투가 잘 보이게 다시 찍어 주세요.</p>
          )}
          {/* 화면에 약 이름이나 사진에서 읽은 글자가 하나라도 있을 때만 (비교할 정보가 있을 때만) */}
          {drugs.some((d) => d.name || d.read_text) && (
            <p className="text-xs text-slate-500">글자를 잘못 읽었을 수 있어요. 봉투와 꼭 비교해 보세요.</p>
          )}
          {state.data.lines?.length > 0 && (
            <details className="text-sm">
              <summary className="cursor-pointer text-slate-600">읽은 글자 전체 보기</summary>
              <p className="mt-2 text-xs text-slate-500">
                <mark className="rounded-sm bg-yellow-200 px-0.5 text-slate-700">노란색</mark> 글자는 흐려서 틀렸을 수 있어요.
              </p>
              <pre className="mt-1 whitespace-pre-wrap rounded bg-slate-50 p-3 text-xs text-slate-700">
                {state.data.lines.map((line, i) => (
                  <MarkedLine key={i} line={line} marks={state.data.line_marks?.[i] ?? []} />
                ))}
              </pre>
            </details>
          )}
        </div>
      )}
    </div>
  )
}
