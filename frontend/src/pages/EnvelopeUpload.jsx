import { Fragment, useEffect, useRef, useState } from 'react'
import { ErrorMessage } from '../components/common/Status.jsx'
import EnvelopePage from '../components/envelope/EnvelopePage.jsx'
import DrugName, { Unread } from '../components/envelope/DrugName.jsx'
import DrugEditor from '../components/envelope/DrugEditor.jsx'
import { OK, useDialog } from '../components/envelope/dialog.jsx'
import { LOOKUP_FAILED_NOTE, applyEdit, canEditName, dosageText, fromInput, isConfirmed, isFound, linkName, sameKey, toInput, toMedication } from '../components/envelope/drugFields.js'
import { addMedication, findHumanDrugIds, listMedications } from '../api'
import {
  chooseName,
  clearEnvelopeAnalysis,
  pickedPhoto,
  clearNameCheck,
  editDrug,
  recheckName,
  setDispenseDate,
  selectPhoto,
  startAnalysis,
  useEnvelopeAnalysis,
} from '../hooks/envelopeAnalysis.js'
import { buttonClass } from '../styles/classes.js'
import { toJpegIfHeic } from '../utils/image.js'
import PhotoModal from '../components/common/PhotoModal.jsx'
import { MAX_DRUG_NAMES } from '../constants/drugs'

// 질문에 넣을 이름: 끝의 괄호 속(성분·규격)을 뺀다 ('세브론캡슐(아세틸시스테인)' → '세브론캡슐')
const askName = (name) => name.replace(/\s*[(_].*$/, '').trim() || name

// 숫자 칸을 서버가 받는 모양으로 (못 읽었거나 숫자가 아니면 null)
const intOrNull = (v) => (v === null || v === undefined || v === '' || !Number.isFinite(Number(v)) ? null : Math.round(Number(v)))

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

// AI 채팅의 약 봉투 모달(2026-12-28)도 이 화면을 그대로 쓴다 (사용자 결정): 분석 상태도 같은 hooks/envelopeAnalysis.
// inModal: 모달 안 (제목은 모달이 보여 줌). embedded: 알약·약봉투 검색 화면(PhotoSearch) 안 (제목은 그 화면이 보여 줌). onAsk: 고른 약으로 채팅에 질문 — 있으면 약마다 체크 칸과 '이 약으로 질문하기'를 보여 준다.
// beforeAnalyze: 분석 전에 부르고 false면 분석하지 않는다 (채팅은 건강정보 동의 — 사진과 찾은 약을 대화에 남기므로)
export default function EnvelopeUpload({ inModal = false, embedded = false, onAsk = null, beforeAnalyze = null } = {}) {
  // 다른 화면에 갔다 오면 화면 밖에 기억해 둔 사진 파일로 되살린다 (그래야 '분석 시작하기'가 눌림)
  const [file, setFile] = useState(() => pickedPhoto())
  // 아이폰 사진(HEIC)을 JPG로 바꾸는 중·실패 안내 (바꾼 JPG로 미리보기·분석을 지금과 똑같이 한다)
  const [prep, setPrep] = useState({ busy: false, error: null })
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

  async function submit(e) {
    e?.preventDefault()
    if (beforeAnalyze && !(await beforeAnalyze())) return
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

  // '새로 분석하기': 분석이 끝난 뒤 사진·결과·고친 값을 모두 지우고 처음 화면으로 (사용자 요청, 확인 창 먼저)
  async function restart() {
    const pick = await ask('분석 결과가 사라져요. 처음으로 돌아갈까요?', [
      { label: '취소', value: null },
      { label: '처음으로', tone: 'primary', value: 'ok' },
    ])
    if (pick !== 'ok') return
    setNeedFix([])
    cancel()
  }

  // 화면(EnvelopePage)의 '새로 분석하기': 옛 '다른 사진 고르기'와 합침 (사용자 요청). 결과가 있으면 확인 창 → 모두 지우고,
  // 그다음 바로 사진 고르는 창을 연다. 분석 전(사진만 고름)이면 확인 없이 사진 고르기만
  async function restartAndPick() {
    if (state.data) {
      const pick = await ask('분석 결과가 사라져요. 새 사진을 고를까요?', [
        { label: '취소', value: null },
        { label: '새 사진 고르기', tone: 'primary', value: 'ok' },
      ])
      if (pick !== 'ok') return
      setNeedFix([])
      cancel()
    }
    fileInput.current?.click()
  }

  // 채팅 모달: 질문에서 뺀 약의 줄 번호 (처음엔 약 데이터에서 확인된 약을 모두 고른 채). 새 분석이면 처음으로
  const [unpicked, setUnpicked] = useState(() => new Set())
  const [asking, setAsking] = useState({ busy: false, error: null })
  useEffect(() => {
    setUnpicked(new Set())
    setAsking({ busy: false, error: null })
  }, [state.data])

  // '이 약으로 질문하기': 고른 약으로 채팅에 묻는다. 채팅 말풍선에는 확인된 약 목록 전체와 조제일자를 남긴다 (사용자 결정 (다))
  async function askInChat() {
    const confirmed = foundRows.filter((i) => isConfirmed(drugs[i], chosen[i]))
    const picked = confirmed.filter((i) => !unpicked.has(i))
    if (!picked.length) {
      await ask(
        confirmed.length
          ? '질문할 약을 하나 이상 골라 주세요.'
          : "약 데이터에서 확인된 약이 없어요. '혹시 이 약인가요?'에서 맞는 약을 먼저 골라 주세요.",
        OK,
      )
      return
    }
    if (picked.length > MAX_DRUG_NAMES) {
      await ask(`한 번에 ${MAX_DRUG_NAMES}개까지 물어볼 수 있어요. (지금 ${picked.length}개)`, OK)
      return
    }
    const row = (i) => {
      const r = recordOf(drugs[i], chosen[i])
      return {
        name: r.name,
        amount: r.amount === null || r.amount === undefined || r.amount === '' ? null : String(r.amount),
        unit: r.unit ?? null,
        times_per_day: intOrNull(r.times_per_day),
        days: intOrNull(r.days),
        timing: r.timing ?? null,
      }
    }
    const card = { drugs: confirmed.map(row), dispense_date: readDate || state.dispenseDate ? date : null }
    setAsking({ busy: true, error: null })
    try {
      // 창을 닫았다 열면 고른 파일은 사라지지만 사진 주소(탭 메모리)는 남아 있어 거기서 다시 꺼낸다. 새로고침했으면 사진 없이
      let photo = file
      if (!photo && state.photoUrl) photo = await fetch(state.photoUrl).then((r) => r.blob()).catch(() => null)
      await onAsk({ file: photo, card, names: [...new Set(picked.map((i) => askName(row(i).name)))] })
      setAsking({ busy: false, error: null })
    } catch (error) {
      setAsking({ busy: false, error })
    }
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
          {onAsk && <th className="w-7 py-2 font-medium"><span className="sr-only">질문할 약</span></th>}
          <th className="py-2 pr-4 font-medium"><span className="sm:hidden">약 이름 · 복용방법</span><span className="hidden sm:inline">약 이름</span></th>
          <th className="hidden py-2 font-medium sm:table-cell">복용방법</th>
          <th className="py-2" aria-label="수정" />
        </tr>
      </thead>
      <tbody>
        {rows.map((i) => {
          const drug = drugs[i]
          return (
          <Fragment key={i}>
            <tr className={`border-b border-slate-100 last:border-0 ${needFix.includes(i) ? 'bg-amber-50' : ''}`}>
              {onAsk && (
                <td className="py-2 pr-2 align-top">
                  {/* 약 데이터에서 확인된 약만 질문에 넣는다 (제안을 아직 고르지 않은 약은 고를 수 없음) */}
                  <input
                    type="checkbox"
                    aria-label={`${drug.name ?? '이 약'} 질문에 넣기`}
                    disabled={!isConfirmed(drug, chosen[i])}
                    title={isConfirmed(drug, chosen[i]) ? '이 약으로 질문해요' : "'혹시 이 약인가요?'에서 맞는 약을 먼저 골라 주세요"}
                    checked={isConfirmed(drug, chosen[i]) && !unpicked.has(i)}
                    onChange={(e) =>
                      setUnpicked((prev) => {
                        const next = new Set(prev)
                        if (e.target.checked) next.delete(i)
                        else next.add(i)
                        return next
                      })
                    }
                    className="mt-1 h-4 w-4 accent-emerald-600"
                  />
                </td>
              )}
              <td className="py-2 pr-4">
                <DrugName
                  drug={drug}
                  chosen={chosen[i]}
                  onChoose={(name) => chooseName(i, name)}
                  drugId={drugIds[linkName(drug, chosen[i])]}
                  check={checkOf(i)}
                  onRecheck={() => recheckName(i, drug.name)}
                />
                {/* 휴대폰: 복용방법을 약 이름 아래에 (세 칸이면 너무 좁아서) */}
                <div className="mt-1 text-slate-600 sm:hidden">{dosageText(drug, chosen[i]) ?? <Unread />}</div>
              </td>
              <td className="hidden py-2 sm:table-cell">{dosageText(drug, chosen[i]) ?? <Unread />}</td>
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
                <td colSpan={onAsk ? 4 : 3} className="pb-3">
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

  // 사진 고르기 (파일 선택 칸·끌어다 놓기 공통). 아이폰 사진(HEIC)은 JPG로 바꾼 뒤 지금과 똑같이 쓴다
  async function pickFile(picked) {
    setPrep({ busy: !!picked, error: null })
    try {
      const f = await toJpegIfHeic(picked)
      setFile(f)
      selectPhoto(f)
      setPrep({ busy: false, error: null })
    } catch {
      setFile(null)
      selectPhoto(null)
      setPrep({ busy: false, error: '사진을 열지 못했어요. JPG나 PNG 사진으로 다시 골라 주세요.' })
    }
  }

  // 분석 결과 내용: 찾은 약 표·조제일자·내 약 목록에 추가·읽은 글자 (채팅 창과 약 봉투 화면이 같이 씀)
  const resultBody = state.data && (
          <>
            <p className="font-semibold">찾은 약 {foundRows.length}개</p>
            {foundRows.length > 0 ? (
              drugTable(foundRows)
            ) : missedRows.length > 0 ? (
              <p className="text-sm text-slate-500">약 데이터에서 찾은 약이 없어요.</p>
            ) : (
              <p className="text-sm text-slate-500">사진에서 약 이름이나 복용방법을 찾지 못했어요. 봉투가 잘 보이게 다시 찍어 주세요.</p>
            )}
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
                  {onAsk && (
                    <button type="button" onClick={askInChat} disabled={asking.busy} className={buttonClass}>
                      {asking.busy ? '대화에 남기는 중…' : '이 약으로 질문하기'}
                    </button>
                  )}
                </div>
                <p className="text-xs text-slate-500">'혹시 이 약인가요?'에서 고른 이름과 '수정'으로 고친 값으로 추가돼요. 읽은 글자 전체는 저장하지 않아요.</p>
              </>
            )}
            <ErrorMessage error={adding.error} />
            <ErrorMessage error={asking.error} />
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
          </>
  )

  // 진행 상황·오류·새로고침 안내
  const statusBody = (
    <>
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
    </>
  )

  // 숨겨 둔 '파일 선택' 칸 (버튼·끌어다 놓기 칸이 연다). 분석 중에는 다른 사진을 고를 수 없다 (사용자 요청)
  const fileField = (
    <input ref={fileInput} type="file" accept="image/*,.heic,.heif" disabled={state.loading}
      onChange={(e) => pickFile(e.target.files[0])} className="sr-only" tabIndex={-1} />
  )
  const prepNote = (
    <>
      {prep.busy && <p className="text-xs text-slate-500">사진 준비 중… (아이폰 사진을 JPG로 바꾸고 있어요)</p>}
      {prep.error && <p className="text-xs text-red-600">{prep.error}</p>}
    </>
  )

  if (!inModal) return (
    <EnvelopePage
      embedded={embedded}
      state={state}
      file={file}
      prep={prep}
      fileField={fileField}
      prepNote={prepNote}
      statusBody={statusBody}
      resultBody={resultBody}
      dialog={dialog}
      onPickClick={() => fileInput.current?.click()}
      onDropFile={pickFile}
      onAnalyze={submit}
      onCancel={cancel}
      onRestart={restartAndPick}
    />
  )

  return (
    // 채팅의 약 봉투 창(inModal): 사진은 버튼 바로 아래 왼쪽, 진행 상황·찾은 약은 오른쪽 (사용자 결정)
    <div className="space-y-4">
      {dialog}
      <div className="w-full space-y-4">
        <p className="text-sm text-slate-500">
          {onAsk
            ? "분석이 끝나면 약을 골라 '이 약으로 질문하기'를 눌러 주세요. 질문하면 사진(줄인 것)과 찾은 약 목록이 이 대화에 남아요."
            : '분석한 사진은 보기용으로 줄여 내 계정에 저장하고, 약 이름과 복용방법을 보여줍니다.'}
        </p>
        <form onSubmit={submit} className="flex flex-wrap items-center gap-2">
          {fileField}
          <button
            type="button"
            onClick={() => fileInput.current?.click()}
            disabled={state.loading}
            className="rounded border border-emerald-600 bg-white px-4 py-2 text-sm font-medium text-emerald-700 hover:bg-emerald-50 disabled:opacity-50"
          >
            {file || state.photoUrl ? '다른 사진' : '사진 업로드'}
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
            <button className={buttonClass} disabled={!file || prep.busy}>분석</button>
          )}
          {!state.loading && state.data && (
            <button
              type="button"
              onClick={restart}
              className="rounded border border-slate-300 bg-white px-4 py-2 text-sm font-medium text-slate-700 hover:bg-slate-50"
            >
              새로 분석하기
            </button>
          )}
        </form>
        {/* 창 안에서는 브라우저 기본 '파일 선택' 칸을 숨기고 고른 파일 이름만 보여 준다 (사용자 요청) */}
        <p className="truncate text-xs text-slate-500">{file ? `고른 사진: ${file.name}` : state.photoUrl ? '앞에서 고른 사진이에요.' : '약 봉투나 처방전 사진을 골라 주세요.'}</p>
        {prepNote}
      </div>
      <div className="flex flex-col gap-6 lg:flex-row lg:items-start">
        <div className="order-2 w-full min-w-0 space-y-4 lg:max-w-[60%]">
          {statusBody}
          {resultBody && <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">{resultBody}</div>}
        </div>
        {(state.data || state.photoUrl) && <AnalyzedPhoto url={state.photoUrl} className="order-1" />}
      </div>
    </div>
  )
}

// 분석한 사진: 오른쪽 칸 너비에 맞추고, 누르면 이 화면 안의 창으로 크게 본다 (사용자 결정, 약 상세 정보 창과 같은 모양).
// 사진은 탭 메모리에만 있어 새로고침하면 안내만 보인다 (사용자 결정 A)
function AnalyzedPhoto({ url, className = '' }) {
  const [open, setOpen] = useState(false)
  return (
    <div className={`min-w-0 flex-1 space-y-2 rounded-lg border border-slate-200 bg-white p-4 lg:sticky lg:top-24 ${className}`}>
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

