import { Fragment, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import DrugName, { Unread } from '../components/envelope/DrugName.jsx'
import DrugEditor from '../components/envelope/DrugEditor.jsx'
import { OK, useDialog } from '../components/envelope/dialog.jsx'
import { LOOKUP_FAILED_NOTE, MISSING_NOTE, applyEdit, canEditName, dosageText, fromInput, isConfirmed, isFound, linkName, sameKey, toInput, toMedication } from '../components/envelope/drugFields.js'
import { addMedication, findHumanDrugIds, listMedications } from '../api'
import {
  chooseName,
  clearEnvelopeAnalysis,
  clearNameCheck,
  editDrug,
  recheckName,
  setDispenseDate,
  selectPhoto,
  startAnalysis,
  useEnvelopeAnalysis,
} from '../hooks/envelopeAnalysis.js'
import { buttonClass } from '../styles/classes.js'

// 분석 결과의 약 하나 → 저장할 기록 (사용자 결정: '혹시 이 약인가요?'에서 고른 이름이 있으면 그 이름,
// 흐려서 못 읽은 약은 사진에서 읽은 글자('?래신정')로 저장). 사진과 읽은 글자 전체는 보내지 않는다
function recordOf(drug, chosen) {
  const read = drug.name ? `${drug.name}${drug.truncated ? '…' : ''}` : drug.read_text
  let status = 'unchecked'
  if (chosen) status = 'chosen'
  else if (drug.verified) status = 'verified'
  else if (drug.unclear) status = 'unclear'
  else if (drug.not_found) status = 'not_found'
  return {
    name: chosen ?? read ?? null,
    status,
    amount: drug.amount ?? null,
    unit: drug.unit ?? (chosen ? drug.suggestion_units?.[chosen] : null) ?? null,
    times_per_day: drug.times_per_day ?? null,
    days: drug.days ?? null,
    timing: drug.timing ?? null,
  }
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
  ['reread', '못 찾은 약을 크게 다시 읽기'], // 못 찾은 약이 있을 때만
  ['finish', '정리'],
]

// 진행 상황: 끝난 단계는 ✔, 지금 단계는 ⏳와 자세한 상황, 남은 단계는 흐리게.
// 글자 읽기는 첫 줄이 나오기 전(사진을 살펴보는 20~30초)에는 지난 초를, 그다음은 읽은 줄 수를 보여 준다 (사용자 결정).
// 읽은 글자 내용은 개인정보가 있어 다 끝나기 전에는 보여 주지 않는다
// readSince: 글자 읽기를 시작한 시각. 다른 화면에 갔다 와도 초를 이어서 센다
function Progress({ step, lines, readSince }) {
  const elapsed = () => (readSince ? Math.floor((Date.now() - readSince) / 1000) : 0)
  const [seconds, setSeconds] = useState(elapsed)
  const looking = step === 'read' && !lines
  useEffect(() => {
    if (!looking) return
    setSeconds(elapsed())
    const timer = setInterval(() => setSeconds(elapsed()), 1000)
    return () => clearInterval(timer)
  }, [looking, readSince])
  const current = STEPS.findIndex(([key]) => key === step)
  return (
    <ol className="space-y-1 rounded-lg border border-slate-200 bg-white p-4 text-sm" aria-live="polite">
      {STEPS.map(([key, label], i) => {
        const done = i < current
        const now = i === current
        if (key === 'reread' && !now) return null
        let detail = null
        if (now && key === 'read') detail = lines ? `${lines}줄 읽었어요` : `사진을 살펴보는 중… ${seconds}초`
        if (now && key === 'reread') detail = '1분쯤 더 걸려요'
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
  // 분석 결과·진행 상황·고른 이름·저장했는지는 화면 밖(hooks/envelopeAnalysis)에 둔다.
  // 다른 화면에 갔다 와도 분석이 계속되고, 결과는 새로고침해도 탭을 닫기 전까지 남는다 (사용자 결정 B)
  const state = useEnvelopeAnalysis()
  const { chosen, progress } = state
  const [ask, dialog] = useDialog()
  // '수정'을 연 줄 번호 (한 번에 한 줄)
  const [editing, setEditing] = useState(null)
  // '내 약 목록에 추가' 전에 고쳐야 하는 줄 번호 (노란 배경)
  const [needFix, setNeedFix] = useState([])
  const [adding, setAdding] = useState({ busy: false, error: null })
  const dateInput = useRef(null)

  // 조제일자: 직접 고른 날짜 → 봉투에서 읽은 날짜 → 오늘 (사용자 결정)
  const readDate = state.data?.dispense_date ?? null
  const now = new Date()
  const today = `${now.getFullYear()}${String(now.getMonth() + 1).padStart(2, '0')}${String(now.getDate()).padStart(2, '0')}`
  const date = state.dispenseDate ?? readDate ?? today
  const dateSource = state.dispenseDate ? 'edited' : readDate ? 'photo' : 'saved'

  // 분석 결과를 바로 내 약 목록에 넣는다 (저장한 기록 표의 '내 약 목록에 추가'와 같은 순서·같은 값, 저장 기록에는 넣지 않음)
  async function addToMedications() {
    setAdding({ busy: false, error: null })
    setNeedFix([])
    // '찾은 약'에서 아직 제안을 고르지 않은 약은 알려 주고 뺀다 (사용자 결정)
    const found = foundRows.map((i) => ({ index: i, ...recordOf(drugs[i], chosen[i]) }))
    const rows = found.filter((r) => isConfirmed(drugs[r.index], chosen[r.index]))
    const waiting = found.filter((r) => !rows.includes(r))
    if (waiting.length) {
      const names = (
        <ul className="mt-2 space-y-0.5 text-left text-xs text-slate-600">
          {waiting.map((r) => (
            <li key={r.index}>· {r.name ?? '흐린 이름'}</li>
          ))}
        </ul>
      )
      if (!rows.length) {
        await ask(
          <>
            <p>'혹시 이 약인가요?'에서 맞는 약을 먼저 골라 주세요.</p>
            {names}
          </>,
          OK,
        )
        return
      }
      const pick = await ask(
        <>
          <p>'혹시 이 약인가요?'에서 아직 고르지 않은 약이 있어요. 이 약은 빼고 추가할까요?</p>
          {names}
        </>,
        [
          { label: '취소', value: null },
          { label: '빼고 추가', tone: 'primary', value: 'ok' },
        ],
      )
      if (pick !== 'ok') return
    }
    // 고쳐야 할 것: 하루 횟수 (이름은 위에서 확인된 약만 남김)
    const problems = rows.filter((r) => !r.times_per_day)
    setNeedFix(problems.map((r) => r.index))
    if (problems.length) {
      await ask(
        <>
          <p>아래 약을 먼저 고쳐 주세요.</p>
          <ul className="mt-2 space-y-0.5 text-left text-xs text-slate-600">
            {problems.map((r) => (
              <li key={r.index}>· {r.name}: 하루 횟수 ('수정')</li>
            ))}
          </ul>
        </>,
        OK,
      )
      return
    }
    // 조제일자를 봉투에서 못 읽어 오늘 날짜를 넣었으면 맞는지 한 번 묻는다 (저장한 기록 표와 같음)
    if (dateSource === 'saved') {
      const pick = await ask(`조제일자를 봉투에서 읽지 못해 오늘(${toInput(date)})로 넣었어요. 이 날짜로 추가할까요?`, [
        { label: '날짜 바꾸기', value: 'change' },
        { label: '이대로 추가', tone: 'primary', value: 'ok' },
      ])
      if (pick === 'change') {
        dateInput.current?.focus()
        dateInput.current?.showPicker?.()
      }
      if (pick !== 'ok') return
    }
    setAdding({ busy: true, error: null })
    try {
      // 이미 내 약 목록에 같은 약이 있으면 한 번 묻는다
      const { items } = await listMedications()
      const have = new Set(items.flatMap((m) => [m.drug_name, m.product_name]).filter(Boolean).map(sameKey))
      const dups = rows.filter((r) => have.has(sameKey(r.name)))
      let targets = rows
      if (dups.length) {
        const pick = await ask(
          <>
            <p>이미 내 약 목록에 있는 약이에요.</p>
            <ul className="mt-2 space-y-0.5 text-left text-xs text-slate-600">
              {dups.map((r) => (
                <li key={r.index}>· {r.name}</li>
              ))}
            </ul>
          </>,
          [
            { label: '취소', value: null },
            { label: '겹치는 약 빼고 추가', tone: 'primary', value: 'skip' },
            { label: '그래도 모두 추가', tone: 'primary', value: 'all' },
          ],
        )
        if (!pick) return
        if (pick === 'skip') targets = rows.filter((r) => !dups.includes(r))
      }
      if (!targets.length) {
        await ask('추가할 약이 없어요.', OK)
        return
      }
      const failed = []
      for (const r of targets) {
        try {
          await addMedication(toMedication(r, date))
        } catch {
          failed.push(r.name)
        }
      }
      const added = targets.length - failed.length
      await ask(
        failed.length
          ? `${added}개를 추가했어요. 추가하지 못한 약: ${failed.join(', ')}`
          : `${added}개를 내 약 목록에 추가했어요. '내 정보' 화면에서 볼 수 있어요.`,
        OK,
      )
    } catch (error) {
      setAdding({ busy: false, error })
      return
    } finally {
      setAdding((a) => ({ ...a, busy: false }))
    }
  }

  function submit(e) {
    e.preventDefault()
    setAdding({ busy: false, error: null })
    setEditing(null)
    setNeedFix([])
    startAnalysis(file)
  }

  // '분석 취소': 분석을 멈추고 고른 사진까지 지워 사진을 넣기 전 화면으로 되돌린다 (사용자 요청)
  function cancel() {
    clearEnvelopeAnalysis()
    setFile(null)
    if (fileInput.current) fileInput.current.value = ''
  }

  // 분석 결과 원본과, '수정'으로 고친 칸을 덮어쓴 약 (화면·저장·내 약 목록은 고친 약을 쓴다)
  const original = state.data?.drugs ?? []
  const drugs = original.map((d, i) => applyEdit(d, state.edits[i], state.checks[i]))
  // DB나 식약처에서 찾은 약의 줄 번호. 못 찾은 글자는 화면에 보여 주지 않는다 (사용자 결정).
  // 보이던 약은 이름을 고쳐 다시 찾는 동안에도 사라지지 않게 원래 결과도 본다
  const foundRows = drugs.map((_, i) => i).filter((i) => isFound(original[i], chosen[i]) || isFound(drugs[i], chosen[i]))
  const missedRows = drugs.map((_, i) => i).filter((i) => !foundRows.includes(i))
  // 화면에 보이는 이름으로 다시 찾은 것만 (이름을 원래대로 되돌렸으면 보이지 않음)
  const checkOf = (i) => (state.checks[i] && state.checks[i].name === drugs[i].name ? state.checks[i] : null)

  // 약 이름 → 약 번호 (이름을 누르면 상세 정보 창을 띄우려고). 확인됨·고른 이름만
  const [drugIds, setDrugIds] = useState({})
  const linkNames = [...new Set(drugs.map((d, i) => linkName(d, chosen[i])).filter(Boolean))]
  const missing = linkNames.filter((n) => !(n in drugIds))
  // 찾을 이름이 바뀔 때만 다시 묻는다 (배열은 매번 새로 만들어져서 글자로 바꿔 비교)
  const missingKey = missing.length ? JSON.stringify(missing) : ''
  useEffect(() => {
    if (!missingKey) return
    const names = JSON.parse(missingKey)
    findHumanDrugIds(names)
      // 못 찾은 이름은 null로 기억해 다시 묻지 않는다. 실패하면 링크 없이 이름만 보여 준다
      .then((body) => setDrugIds((m) => ({ ...m, ...Object.fromEntries(names.map((n) => [n, body.ids[n] ?? null])) })))
      .catch(() => {})
  }, [missingKey])

  // 약 이름·복용방법·'수정' 표
  const drugTable = (rows) => (
    <table className="w-full text-sm">
      <thead>
        <tr className="border-b border-slate-200 text-left text-slate-500">
          <th className="py-2 pr-4 font-medium">약 이름</th>
          <th className="py-2 font-medium">복용방법</th>
          <th className="py-2" aria-label="수정" />
        </tr>
      </thead>
      <tbody>
        {rows.map((i) => {
          const drug = drugs[i]
          return (
          <Fragment key={i}>
            <tr className={`border-b border-slate-100 last:border-0 ${needFix.includes(i) ? 'bg-amber-50' : ''}`}>
              <td className="py-2 pr-4">
                <DrugName
                  drug={drug}
                  chosen={chosen[i]}
                  onChoose={(name) => chooseName(i, name)}
                  drugId={drugIds[linkName(drug, chosen[i])]}
                  check={checkOf(i)}
                  onRecheck={() => recheckName(i, drug.name)}
                />
              </td>
              <td className="py-2">{dosageText(drug, chosen[i]) ?? <Unread />}</td>
              <td className="py-2 pl-2 text-right align-top">
                {editing !== i && (
                  <button
                    type="button"
                    onClick={() => setEditing(i)}
                    className="whitespace-nowrap rounded border border-slate-300 px-2 py-1 text-xs text-slate-600 hover:bg-slate-50"
                  >
                    수정
                  </button>
                )}
              </td>
            </tr>
            {editing === i && (
              <tr>
                <td colSpan={3} className="pb-3">
                  <DrugEditor
                    drug={drug}
                    chosen={chosen[i]}
                    nameEditable={canEditName(original[i])}
                    onSave={(values) => {
                      editDrug(i, values)
                      // 이름을 실제로 바꿨으면 고친 이름으로 약 데이터를 다시 찾는다. 있으면 '찾은 약'으로 올라간다 (사용자 결정)
                      const name = values.name?.trim()
                      if (name !== undefined) {
                        const prev = state.checks[i]
                        if (!name || name === (original[i].name ?? '').trim()) clearNameCheck(i)
                        else if (prev?.name !== name || prev.status === 'error') recheckName(i, name)
                      }
                      setEditing(null)
                      setNeedFix((list) => list.filter((n) => n !== i))
                    }}
                    onCancel={() => setEditing(null)}
                  />
                </td>
              </tr>
            )}
          </Fragment>
          )
        })}
      </tbody>
    </table>
  )

  return (
    // 오른쪽 '저장한 기록' 표는 화면에서 뺐다 (사용자 결정, 서버의 저장 기록 API는 그대로).
    // 분석이 끝나면 오른쪽에 분석한 사진을 보여 준다 (사용자 요청, 좁은 화면에서는 결과 아래)
    // 위쪽(제목·사진 고르기·진행 상황)은 한 줄로 두고, 아래에 '찾은 약' 칸과 분석한 사진 칸의 윗줄을 맞춘다 (사용자 요청)
    <div className="space-y-4">
      <div className="w-full max-w-2xl space-y-4">
        <PageTitle>약 봉투 사진 분석</PageTitle>
        <p className="text-sm text-slate-500">사진은 서버에 저장하지 않고, 약 이름과 복용방법만 보여줍니다.</p>
        <form onSubmit={submit} className="flex items-center gap-2">
          {/* 분석 중에는 다른 사진을 고를 수 없다 (사용자 요청) */}
          <input ref={fileInput} type="file" accept="image/*" required disabled={state.loading} onChange={(e) => {
            setFile(e.target.files[0])
            selectPhoto(e.target.files[0])
          }} className="text-sm disabled:opacity-50" />
          <button
            type="button"
            onClick={() => fileInput.current?.click()}
            disabled={state.loading}
            className="rounded border border-emerald-600 bg-white px-4 py-2 text-sm font-medium text-emerald-700 hover:bg-emerald-50 disabled:opacity-50"
          >
            사진 업로드
          </button>
          {state.loading ? (
            <button
              type="button"
              onClick={cancel}
              className="rounded border border-slate-300 bg-white px-4 py-2 text-sm font-medium text-slate-700 hover:bg-slate-50"
            >
              분석 취소
            </button>
          ) : (
            <button className={buttonClass} disabled={!file}>분석</button>
          )}
        </form>
      </div>
      <div className="flex flex-col gap-6 lg:flex-row lg:items-start">
        {/* 왼쪽 칸: 진행 상황·오류·찾은 약. 분석 전·중·후 모두 오른쪽 사진의 윗줄이 이 칸과 맞는다 (사용자 요청) */}
        <div className="w-full min-w-0 max-w-2xl space-y-4">
        {state.loading && <Progress step={progress.step} lines={progress.lines} readSince={progress.readSince} />}
        <ErrorMessage error={state.error} />
        {/* OCR 서버가 보낸 오류 문장 (사용자 결정: 원인을 볼 수 있게 작은 회색 글씨로) */}
        {state.error?.details?.server_message && (
          <p className="-mt-1 px-3 text-xs text-slate-400">OCR 서버 내용: {state.error.details.server_message}</p>
        )}
        {state.interrupted && (
          <p className="rounded border border-amber-200 bg-amber-50 p-3 text-sm text-amber-800">
            분석하는 중에 새로고침해서 분석이 멈췄어요. 사진을 다시 골라 분석해 주세요.
          </p>
        )}
        {state.data && (
          <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
            <p className="font-semibold">찾은 약 {foundRows.length}개</p>
            {foundRows.length > 0 ? (
              drugTable(foundRows)
            ) : missedRows.length > 0 ? (
              <p className="text-sm text-slate-500">약 데이터에서 찾은 약이 없어요.</p>
            ) : (
              <p className="text-sm text-slate-500">사진에서 약 이름이나 복용방법을 찾지 못했어요. 봉투가 잘 보이게 다시 찍어 주세요.</p>
            )}
            {drugs.length > 0 && <p className="text-xs text-amber-700">{MISSING_NOTE}</p>}
            {missedRows.some((i) => drugs[i].lookup_failed) && <p className="text-xs text-amber-700">{LOOKUP_FAILED_NOTE}</p>}
            {foundRows.length > 0 && (
              <>
                <label className="flex flex-wrap items-center gap-2 text-sm">
                  <span className="text-slate-600">조제일자</span>
                  <input
                    ref={dateInput}
                    type="date"
                    value={toInput(date)}
                    onChange={(e) => e.target.value && setDispenseDate(fromInput(e.target.value))}
                    className="rounded border border-slate-300 px-2 py-1"
                  />
                  <span className={`text-xs ${dateSource === 'saved' ? 'text-amber-700' : 'text-slate-400'}`}>
                    ({{ photo: '봉투에서 읽음', saved: '봉투에서 못 읽어 오늘 날짜', edited: '직접 고름' }[dateSource]})
                  </span>
                </label>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={addToMedications}
                    disabled={adding.busy}
                    className={buttonClass}
                  >
                    {adding.busy ? '추가하는 중…' : '내 약 목록에 추가'}
                  </button>
                  {dialog}
                </div>
                <p className="text-xs text-slate-500">'혹시 이 약인가요?'에서 고른 이름과 '수정'으로 고친 값으로 추가돼요. 사진과 읽은 글자는 저장하지 않아요.</p>
              </>
            )}
            <ErrorMessage error={adding.error} />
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
        {(state.data || state.photoUrl) && <AnalyzedPhoto url={state.photoUrl} />}
      </div>
    </div>
  )
}

// 분석한 사진: 오른쪽 칸 너비에 맞추고, 누르면 이 화면 안의 창으로 크게 본다 (사용자 결정, 약 상세 정보 창과 같은 모양).
// 사진은 탭 메모리에만 있어 새로고침하면 안내만 보인다 (사용자 결정 A)
function AnalyzedPhoto({ url }) {
  const [open, setOpen] = useState(false)
  return (
    <div className="min-w-0 flex-1 space-y-2 rounded-lg border border-slate-200 bg-white p-4 lg:sticky lg:top-24">
      <p className="font-semibold">분석한 사진</p>
      {url ? (
        <>
          <button type="button" onClick={() => setOpen(true)} title="크게 보기" className="block w-full cursor-zoom-in">
            <img src={url} alt="분석한 약 봉투 사진" className="max-h-[75vh] w-full rounded border border-slate-100 object-contain" />
          </button>
          <p className="text-xs text-slate-500">사진을 누르면 크게 볼 수 있어요.</p>
          {open && <PhotoModal url={url} onClose={() => setOpen(false)} />}
        </>
      ) : (
        <p className="text-sm text-slate-500">사진은 새로고침하면 사라져요. 다시 보려면 사진을 골라 다시 분석해 주세요.</p>
      )}
    </div>
  )
}

// 사진 크게 보기 창: 줄이지 않은 원본 파일을 처음엔 창 크기에 맞춰 보여 준다. ✕·Esc·바깥 누르기로 닫힘 (DrugDetailModal과 같은 방식).
// 확대·축소: ＋/－ 버튼, 마우스 휠, '창에 맞추기'·'원본 크기'. 확대하면 끌어서 옮긴다 (사용자 요청)
// 창 자체는 머리줄을 끌어 옮기고, 머리줄을 두 번 누르면 가운데로 돌아간다 (사용자 요청)
const ZOOM_MIN = 0.1 // 원본 대비 배율
const ZOOM_MAX = 4

// 배율 칸: 누르면 정해 둔 배율 목록이 나오고, 숫자를 직접 쳐서 Enter를 눌러도 바뀐다 (사용자 결정).
// 범위(10~400%) 밖의 숫자는 가장 가까운 끝값으로, 숫자가 아니면 원래 배율로 되돌린다
const ZOOM_PRESETS = [25, 50, 100, 150, 200, 300]

function ZoomInput({ percent, onChange }) {
  const [text, setText] = useState(null) // 고치는 중인 글자 (null이면 지금 배율을 보여 줌)
  const [open, setOpen] = useState(false)

  function apply(value) {
    const n = parseFloat(String(value).replace('%', ''))
    if (Number.isFinite(n) && n > 0) onChange(Math.min(ZOOM_MAX * 100, Math.max(ZOOM_MIN * 100, n)))
    setText(null)
    setOpen(false)
  }

  return (
    <div className="relative">
      <input
        type="text"
        inputMode="decimal"
        aria-label="배율"
        value={text ?? `${percent}%`}
        onFocus={(e) => {
          setText(String(percent))
          setOpen(true)
          requestAnimationFrame(() => e.target.select())
        }}
        onChange={(e) => setText(e.target.value)}
        onBlur={() => {
          setText(null)
          setOpen(false)
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            apply(text)
            e.currentTarget.blur()
          } else if (e.key === 'Escape') {
            // 창은 닫지 않고 배율 칸만 그만 고친다
            e.stopPropagation()
            e.currentTarget.blur()
          }
        }}
        className="w-16 rounded border border-slate-300 bg-white px-1 py-1 text-center text-sm tabular-nums text-slate-700 hover:bg-slate-50 focus:border-emerald-500 focus:outline-none"
      />
      {open && (
        <ul className="absolute left-1/2 top-full z-10 mt-1 w-20 -translate-x-1/2 overflow-hidden rounded border border-slate-200 bg-white py-1 text-sm shadow-lg">
          {ZOOM_PRESETS.map((p) => (
            <li key={p}>
              <button
                type="button"
                // 누르는 순간 칸에서 포커스가 빠져 목록이 닫히지 않게
                onMouseDown={(e) => e.preventDefault()}
                onClick={(e) => {
                  apply(p)
                  e.currentTarget.closest('div')?.querySelector('input')?.blur()
                }}
                className={`w-full px-2 py-1 text-center tabular-nums hover:bg-emerald-50 ${p === percent ? 'font-semibold text-emerald-700' : 'text-slate-700'}`}
              >
                {p}%
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

function PhotoModal({ url, onClose }) {
  const box = useRef(null)
  const [natural, setNatural] = useState(null) // 원본 크기 {w, h}
  const [scale, setScale] = useState(null) // 원본 대비 배율 (null이면 창에 맞춤)
  const drag = useRef(null)
  // 창 위치: 머리줄을 끌어 옮긴 만큼 (처음엔 가운데, 사용자 요청)
  const [offset, setOffset] = useState({ x: 0, y: 0 })
  const move = useRef(null)
  const downOnBackdrop = useRef(false)

  useEffect(() => {
    const onKey = (e) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', onKey)
    // 창이 열린 동안 뒤 화면은 스크롤되지 않게
    const overflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    return () => {
      window.removeEventListener('keydown', onKey)
      document.body.style.overflow = overflow
    }
  }, [onClose])

  // 창에 다 들어오는 배율 (작은 사진은 키우지 않음)
  const fitScale = () => {
    const el = box.current
    if (!el || !natural) return 1
    return Math.min(1, (el.clientWidth - 24) / natural.w, (el.clientHeight - 24) / natural.h)
  }
  const current = scale ?? fitScale()
  const clamp = (v) => Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, v))

  // 배율을 바꾸면서 (cx, cy) 지점(상자 기준, 없으면 가운데)에 있던 사진 부분이 그 자리에 남게 한다.
  // 사진이 상자보다 작으면 가운데 놓여 여백이 생기므로, 사진 위 위치(원본 픽셀)로 바꿔 기억했다가 새 크기로 그린 뒤 스크롤을 맞춘다
  const img = useRef(null)
  const anchor = useRef(null)
  function zoomTo(next, cx, cy) {
    const el = box.current
    next = clamp(next)
    if (el && img.current && natural) {
      const x = cx ?? el.clientWidth / 2
      const y = cy ?? el.clientHeight / 2
      const r = img.current.getBoundingClientRect()
      const b = el.getBoundingClientRect()
      const px = Math.min(natural.w, Math.max(0, (b.left + x - r.left) / current))
      const py = Math.min(natural.h, Math.max(0, (b.top + y - r.top) / current))
      anchor.current = { x, y, px, py, scale: next }
    }
    setScale(next)
  }

  useLayoutEffect(() => {
    const a = anchor.current
    const el = box.current
    if (!a || !el || !img.current) return
    anchor.current = null
    const r = img.current.getBoundingClientRect()
    const b = el.getBoundingClientRect()
    // 사진 왼쪽 위가 스크롤 내용 안에서 놓인 자리
    const left = r.left - b.left + el.scrollLeft
    const top = r.top - b.top + el.scrollTop
    el.scrollLeft = left + a.px * a.scale - a.x
    el.scrollTop = top + a.py * a.scale - a.y
  }, [scale])

  // 휠로 확대·축소 (뒤 화면이 스크롤되지 않게 passive가 아닌 이벤트로 받음)
  useEffect(() => {
    const el = box.current
    if (!el) return
    const onWheel = (e) => {
      e.preventDefault()
      const r = el.getBoundingClientRect()
      zoomTo(current * (e.deltaY < 0 ? 1.15 : 1 / 1.15), e.clientX - r.left, e.clientY - r.top)
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  })

  // 확대한 사진은 끌어서 옮긴다
  const onPointerDown = (e) => {
    const el = box.current
    drag.current = { x: e.clientX, y: e.clientY, left: el.scrollLeft, top: el.scrollTop }
    el.setPointerCapture(e.pointerId)
  }
  const onPointerMove = (e) => {
    const d = drag.current
    if (!d) return
    box.current.scrollLeft = d.left - (e.clientX - d.x)
    box.current.scrollTop = d.top - (e.clientY - d.y)
  }
  const endDrag = () => {
    drag.current = null
  }

  // 머리줄을 끌어 창을 옮긴다. 버튼·배율 칸을 누를 때는 옮기지 않고, 머리줄이 화면 밖으로 다 나가지 않게 막는다
  const onHeaderDown = (e) => {
    if (e.button !== 0 || e.target.closest('button, input, ul')) return
    const rect = e.currentTarget.parentElement.getBoundingClientRect()
    move.current = { x: e.clientX, y: e.clientY, ox: offset.x, oy: offset.y, rect }
    e.currentTarget.setPointerCapture(e.pointerId)
    e.preventDefault()
  }
  const onHeaderMove = (e) => {
    const m = move.current
    if (!m) return
    const keep = 80 // 화면 안에 남길 창 너비(px)
    const dx = Math.min(window.innerWidth - keep - m.rect.left, Math.max(keep - m.rect.right, e.clientX - m.x))
    const dy = Math.min(window.innerHeight - 48 - m.rect.top, Math.max(-m.rect.top, e.clientY - m.y))
    setOffset({ x: m.ox + dx, y: m.oy + dy })
  }
  const endMove = () => {
    move.current = null
  }

  const tool = 'rounded border border-slate-300 bg-white px-2.5 py-1 text-sm text-slate-700 hover:bg-slate-100 disabled:opacity-40'

  return createPortal(
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      // 창을 끌다가 바깥에서 손을 떼도 닫히지 않게, 바깥에서 눌렀다 뗐을 때만 닫는다
      onPointerDown={(e) => {
        downOnBackdrop.current = e.target === e.currentTarget
      }}
      onClick={(e) => {
        if (downOnBackdrop.current && e.target === e.currentTarget) onClose()
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="분석한 사진"
        className="flex h-[90vh] w-full max-w-5xl flex-col rounded-lg bg-slate-50 shadow-xl"
        style={{ transform: `translate(${offset.x}px, ${offset.y}px)` }}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          className="flex cursor-move touch-none select-none flex-wrap items-center justify-between gap-3 rounded-t-lg border-b border-slate-200 bg-white px-5 py-3"
          title="끌어서 창을 옮길 수 있어요 (두 번 누르면 가운데로)"
          onPointerDown={onHeaderDown}
          onPointerMove={onHeaderMove}
          onPointerUp={endMove}
          onPointerCancel={endMove}
          onDoubleClick={(e) => !e.target.closest('button, input, ul') && setOffset({ x: 0, y: 0 })}
        >
          <p className="text-lg font-bold text-slate-900">분석한 사진</p>
          <div className="flex flex-wrap items-center gap-1.5">
            <button type="button" className={tool} onClick={() => zoomTo(current / 1.25)} disabled={current <= ZOOM_MIN} aria-label="축소">－</button>
            <ZoomInput percent={Math.round(current * 100)} onChange={(p) => zoomTo(p / 100)} />
            <button type="button" className={tool} onClick={() => zoomTo(current * 1.25)} disabled={current >= ZOOM_MAX} aria-label="확대">＋</button>
            <button type="button" className={tool} onClick={() => setScale(null)}>창에 맞추기</button>
            <button type="button" className={tool} onClick={() => zoomTo(1)}>원본 크기</button>
            <button type="button" onClick={onClose} aria-label="닫기" className="ml-2 rounded px-2 py-1 text-slate-500 hover:bg-slate-100">
              ✕
            </button>
          </div>
        </div>
        <div
          ref={box}
          className="flex min-h-0 flex-1 cursor-grab overflow-auto p-3 active:cursor-grabbing"
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={endDrag}
          onPointerCancel={endDrag}
        >
          <img
            ref={img}
            src={url}
            alt="분석한 약 봉투 사진 원본"
            draggable={false}
            onLoad={(e) => setNatural({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
            style={natural ? { width: natural.w * current, height: natural.h * current, maxWidth: 'none' } : { visibility: 'hidden' }}
            className="m-auto shrink-0 select-none"
          />
        </div>
        <p className="border-t border-slate-200 px-5 py-2 text-xs text-slate-500">마우스 휠로 확대·축소하고, 사진을 끌어서 옮길 수 있어요. 창은 위 제목 줄을 끌어서 옮겨요.</p>
      </div>
    </div>,
    document.body,
  )
}
