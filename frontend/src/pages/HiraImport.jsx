import { useEffect, useRef, useState } from 'react'
import { CountSelect, PageNav } from '../components/common/PagingControls.jsx'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { DOSE_PDF_FIELDS, HEALTH_INFO_CONSENT, VISIT_PDF_FIELDS, agreeConsent, checkHiraPdf, getConsent, hiraPdfToData, importHiraPdfData } from '../api'
import { buttonClass, inputClass } from '../styles/classes.js'
import { useDraggable } from '../hooks/useDraggable.js'

// 심평원 내 진료정보 열람(PDF) 가져오기: 안내 → 파일 올리기 → 미리보기·고치기 → 결과
const STEPS = ['파일 올리기', '미리보기', '결과 확인']

function groupBy(rows, key) {
  const map = new Map()
  for (const r of rows) {
    const k = r[key] || '날짜 없음'
    if (!map.has(k)) map.set(k, [])
    map.get(k).push(r)
  }
  // 날짜 내림차순 (YYYYMMDD 문자열이라 사전식 정렬이 날짜 순서와 같다)
  return [...map.entries()].sort((a, b) => (a[0] < b[0] ? 1 : -1))
}

// 날짜를 YYYY.MM.DD로 보여준다
function prettyDate(s) {
  return /^\d{8}$/.test(s || '') ? `${s.slice(0, 4)}.${s.slice(4, 6)}.${s.slice(6, 8)}` : (s || '날짜 없음')
}

// 펼침 행 편집기. fields 정의대로 라벨+입력을 깐다
function RowEditor({ fields, row, onChange, onRemove }) {
  const [open, setOpen] = useState(false)
  const set = (key, value) => onChange({ ...row, [key]: value })
  return (
    <div className="rounded-lg border border-slate-200 bg-white">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm hover:bg-slate-50"
      >
        <span className="text-slate-400">{open ? '▾' : '▸'}</span>
        <span className="min-w-0 flex-1 truncate font-medium">{row._title}</span>
        {row._badge && (
          <span className="shrink-0 rounded-full bg-slate-100 px-2 py-0.5 text-xs text-slate-500">{row._badge}</span>
        )}
        <span
          role="button"
          tabIndex={0}
          aria-label="행 삭제"
          onClick={(e) => { e.stopPropagation(); onRemove() }}
          onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.stopPropagation(); onRemove() } }}
          className="shrink-0 rounded px-2 py-0.5 text-slate-400 hover:bg-slate-100"
        >
          ✕
        </span>
      </button>
      {open && (
        <div className="grid grid-cols-1 gap-2 border-t border-slate-100 p-3 sm:grid-cols-2">
          {fields.map((f) => (
            <label key={f.key} className="block text-xs text-slate-500">
              {f.label}
              <input
                className={`${inputClass} mt-0.5 w-full`}
                value={row[f.key] ?? ''}
                onChange={(e) => set(f.key, e.target.value)}
              />
            </label>
          ))}
        </div>
      )}
    </div>
  )
}

export default function HiraImport({ onImported } = {}) {
  const [step, setStep] = useState(0)
  const [tab, setTab] = useState('doses')
  // 올린 PDF 목록. 표 제목으로 투약·진료를 자동 구분하므로 칸 구별 없이 몇 개든 받는다
  const [files, setFiles] = useState([])
  const [dragging, setDragging] = useState(false)
  const [birthdate, setBirthdate] = useState('')
  const [doses, setDoses] = useState(null)
  const [visits, setVisits] = useState(null)
  const [perFile, setPerFile] = useState([])
  const [parseSkipped, setParseSkipped] = useState(0)
  const [result, setResult] = useState(null)
  const [consentOpen, setConsentOpen] = useState(false)
  const [textOpen, setTextOpen] = useState(false) // 동의서 '전체 전문 보기' 접힘 상태
  // 동의서 창은 제목 줄을 끌어 옮기고, 다시 열면 가운데에서 시작 (사용자 요청)
  const { boxProps: consentBox, handleProps: consentHandle, reset: resetConsentPos } = useDraggable()
  useEffect(() => {
    if (consentOpen) resetConsentPos()
  }, [consentOpen, resetConsentPos])
  const [consentedVersion, setConsentedVersion] = useState(null)
  // 서버의 동의서(제목·전문·버전·동의 여부). 이미 지금 버전에 동의했으면 동의서 창을 건너뛴다
  const [consent, setConsent] = useState(null)
  const [state, setState] = useState({ error: null, loading: false })
  // 미리보기 쪽 나누기. 날짜 그룹 기준으로 한 쪽에 5·10·20개 (기본 10)
  const [groupsPage, setGroupsPage] = useState(1)
  const [groupsPerPage, setGroupsPerPage] = useState(10)
  // 목록이 길어 저장 버튼이 화면 밖으로 밀리면 하단에 고정 바를 띄운다
  const [barVisible, setBarVisible] = useState(false)
  const sentinelRef = useRef(null)
  const filePickerRef = useRef(null)

  // 화면 밖(또는 다른 요소)에 PDF를 놓아도 브라우저가 파일로 이동하지 않게 막는다
  useEffect(() => {
    const block = (e) => { e.preventDefault() }
    window.addEventListener('dragover', block)
    window.addEventListener('drop', block)
    return () => {
      window.removeEventListener('dragover', block)
      window.removeEventListener('drop', block)
    }
  }, [])

  // 인라인 저장 버튼이 화면 밖으로 나갔을 때만 고정 바를 보여준다
  useEffect(() => {
    if (step !== 1 || !sentinelRef.current) return
    const el = sentinelRef.current
    const observer = new IntersectionObserver(([entry]) => setBarVisible(!entry.isIntersecting))
    observer.observe(el)
    return () => observer.disconnect()
  }, [step, doses, visits, tab])

  // 드래그로 올린 파일 검사·추가 (같은 이름·크기는 건너뛴다)
  function addFiles(fileList) {
    const incoming = Array.from(fileList || [])
    if (!incoming.length) return
    const next = [...files]
    for (const file of incoming) {
      try {
        checkHiraPdf(file)
      } catch (error) {
        setState({ error, loading: false })
        return
      }
      if (next.some((f) => f.name === file.name && f.size === file.size)) continue
      next.push(file)
    }
    setFiles(next)
    setState({ error: null, loading: false })
  }

  function removeFile(i) {
    setFiles(files.filter((_, j) => j !== i))
  }

  useEffect(() => {
    getConsent(HEALTH_INFO_CONSENT)
      .then((c) => {
        setConsent(c)
        if (c.agreed) setConsentedVersion(c.version)
      })
      .catch(() => {}) // 못 받으면 불러오기를 누를 때 다시 받는다
  }, [])

  // 불러오기를 누르면 (아직 동의하지 않았으면) 동의서 전문 모달이 먼저 뜬다. 동의해야 파싱으로 넘어간다
  async function parse(e) {
    e.preventDefault()
    if (consentedVersion) {
      await doParse()
      return
    }
    if (!consent) {
      try {
        const c = await getConsent(HEALTH_INFO_CONSENT)
        setConsent(c)
        if (c.agreed) {
          setConsentedVersion(c.version)
          await doParse()
          return
        }
      } catch (error) {
        setState({ error, loading: false })
        return
      }
    }
    setConsentOpen(true)
  }

  async function agreeAndParse() {
    try {
      const c = await agreeConsent(HEALTH_INFO_CONSENT, consent.version)
      setConsent(c)
      setConsentedVersion(c.version)
    } catch (error) {
      setConsentOpen(false)
      setState({ error, loading: false })
      return
    }
    setConsentOpen(false)
    await doParse()
  }

  async function doParse() {
    setState({ error: null, loading: true })
    setResult(null)
    try {
      const data = await hiraPdfToData(files, birthdate)
      setPerFile(data.perFile)
      setDoses(data.doses)
      setVisits(data.visits)
      setParseSkipped(data.skipped || 0)
      setTab(data.doses.length ? 'doses' : 'visits')
      setGroupsPage(1)
      setBarVisible(false)
      setStep(1)
      setState({ error: null, loading: false })
    } catch (error) {
      setState({ error, loading: false })
    }
  }

  function editRow(list, setList, i, next) {
    setList(list.map((r, j) => (j === i ? next : r)))
  }

  function removeRow(list, setList, i) {
    setList(list.filter((_, j) => j !== i))
  }

  async function save() {
    const emptyDoses = doses.map((r, i) => (!r.product_name.trim() ? i + 1 : -1)).filter((i) => i > 0)
    if (emptyDoses.length) {
      setState({ error: new Error(`투약 ${emptyDoses.join(',')}행의 약품명을 입력하세요.`), loading: false })
      return
    }
    // 상병은 진료의 핵심이라 빈 주상병명은 저장 전에 막는다 (파싱 단계에서 상병 없는 표는 이미 걸렀음)
    const emptyVisits = visits.map((r, i) => (!r.disease_name.trim() ? i + 1 : -1)).filter((i) => i > 0)
    if (emptyVisits.length) {
      setState({ error: new Error(`진료 ${emptyVisits.join(',')}행의 주상병명을 입력하세요.`), loading: false })
      return
    }
    if (!consentedVersion) {
      setState({ error: new Error('민감정보 수집·이용에 동의해야 저장할 수 있습니다.'), loading: false })
      return
    }
    setState({ error: null, loading: true })
    try {
      const data = await importHiraPdfData(doses, visits, consentedVersion)
      setResult(data)
      setStep(2)
      setState({ error: null, loading: false })
      onImported?.()
    } catch (error) {
      setState({ error, loading: false })
    }
  }

  function reset() {
    setStep(0)
    setTab('doses')
    setDoses(null)
    setVisits(null)
    setPerFile([])
    setResult(null)
    setFiles([])
    setDragging(false)
    setBirthdate('')
    setGroupsPage(1)
    setBarVisible(false)
    setConsentOpen(false)
    // 서버에 남은 동의는 그대로 — 다시 가져올 때 동의서를 또 묻지 않는다
    setConsentedVersion(consent?.agreed ? consent.version : null)
    setState({ error: null, loading: false })
  }

  const totalRows = (doses?.length || 0) + (visits?.length || 0)

  // 미리보기: 지금 탭의 행을 날짜별로 묶고 쪽 나눈다
  const groups = step === 1 && doses && visits
    ? groupBy((tab === 'doses' ? doses : visits).map((r, i) => ({ ...r, _i: i })), tab === 'doses' ? 'dispense_date' : 'visit_date')
    : []
  const groupPages = Math.max(1, Math.ceil(groups.length / groupsPerPage))
  const safeGroupPage = Math.min(Math.max(groupsPage, 1), groupPages)
  const pageGroups = groups.slice((safeGroupPage - 1) * groupsPerPage, safeGroupPage * groupsPerPage)

  return (
    <div className="mx-auto max-w-3xl space-y-6">
      <PageTitle feature="F01">심평원 진료정보 가져오기</PageTitle>

      <ol className="flex items-center gap-2 text-sm">
        {STEPS.map((label, i) => (
          <li key={label} className="flex items-center gap-2">
            <span className={`flex h-6 w-6 items-center justify-center rounded-full text-xs font-semibold ${i <= step ? 'bg-emerald-600 text-white' : 'bg-slate-200 text-slate-500'}`}>
              {i + 1}
            </span>
            <span className={i <= step ? 'font-semibold' : 'text-slate-400'}>{label}</span>
            {i < STEPS.length - 1 && <span className="mx-1 text-slate-300">→</span>}
          </li>
        ))}
      </ol>

      {step === 0 && (
        <>
          <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-4 text-sm">
            <p className="font-semibold">PDF 받는 법</p>
            <ol className="list-inside list-decimal space-y-1 text-slate-600">
              <li>
                <a href="https://www.hira.or.kr/dummy.do?pgmid=HIRAA030009200000&WT.gnb=%EB%82%B4+%EC%A7%84%EB%A3%8C%EC%A0%95%EB%B3%B4+%EC%97%B4%EB%9E%8C" target="_blank" rel="noreferrer" className="text-emerald-700 underline">
                  건강보험심사평가원 - 내 진료정보 열람
                </a>
                {' '}홈페이지에서 ‘내 진료정보 열람’을 엽니다.
              </li>
              <li>본인인증 뒤 진료정보를 상병표시 체크박스 후 기본진료내역, 처방조제정보 각각의 다운로드 버튼을 눌러 파일 2개를 다운 받습니다.</li>
              <li>내려받은 파일들을 아래 칸에 놓거나 클릭해서 선택하고, 생년월일을 입력합니다.</li>
            </ol>
            <p className="text-slate-500">
              파일과 생년월일은 이 브라우저에서만 쓰고 서버로 보내지 않습니다. 서버에는 표의 투약·진료 행만 저장됩니다.
            </p>
          </div>

          <form onSubmit={parse} className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
            {/* 파일 올리기: 클릭 또는 드래그. 표 제목으로 내용을 직접 구분하므로 두 파일을 한 번에 놓아도 됩니다 */}
            <button
              type="button"
              onClick={() => filePickerRef.current?.click()}
              onDragOver={(e) => { e.preventDefault(); setDragging(true) }}
              onDragEnter={(e) => { e.preventDefault(); setDragging(true) }}
              onDragLeave={(e) => { e.preventDefault(); if (!e.currentTarget.contains(e.relatedTarget)) setDragging(false) }}
              onDrop={(e) => { e.preventDefault(); setDragging(false); addFiles(e.dataTransfer.files) }}
              className={`block w-full rounded-lg border-2 border-dashed p-4 text-center transition-colors ${dragging ? 'border-emerald-500 bg-emerald-50' : 'border-slate-300 hover:border-emerald-400 hover:bg-slate-50'}`}
            >
              <span className="text-sm font-semibold">
                {dragging ? '여기에 놓으세요' : 'PDF 파일을 여기로 끌어다 놓거나 클릭해서 선택'}
              </span>
              <span className="mt-1 block text-xs text-slate-500">
                기본진료내역 · 처방조제정보 두 파일 모두 가능 (순서 무관, 여러 개 한 번에 가능)
              </span>
            </button>
            <input
              ref={filePickerRef}
              type="file"
              accept=".pdf"
              multiple
              hidden
              onChange={(e) => { addFiles(e.target.files); e.target.value = '' }}
            />

            {files.length > 0 && (
              <ul className="space-y-1">
                {files.map((file, i) => (
                  <li key={`${file.name}-${i}`} className="flex items-center gap-2 rounded-lg border border-slate-200 bg-slate-50 px-3 py-1.5 text-sm">
                    <span className="min-w-0 flex-1 truncate">{file.name}</span>
                    <span className="shrink-0 text-xs text-slate-400">{(file.size / 1024 / 1024).toFixed(1)}MB</span>
                    <button type="button" aria-label={`${file.name} 제거`} onClick={() => removeFile(i)} className="shrink-0 rounded px-1 text-slate-400 hover:bg-slate-200 hover:text-slate-600">
                      ✕
                    </button>
                  </li>
                ))}
              </ul>
            )}

            <input
              className={`${inputClass} w-full`}
              placeholder="파일 비밀번호 (생년월일 8자리)"
              inputMode="numeric"
              maxLength={8}
              required
              value={birthdate}
              onChange={(e) => setBirthdate(e.target.value)}
            />
            <ErrorMessage error={state.error} />
            <button className={buttonClass} disabled={files.length === 0 || state.loading}>불러오기</button>

            <p className="text-red-600 text-sm">
              기본진료내역, 처방조제정보 등은 개인 민감정보에 해당합니다. 동의는 철회하기 전까지 계속 유효해요.
            </p>
          </form>

          {consentOpen && (
            <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4" role="dialog" aria-modal="true" aria-label={consent?.title}>
              <div className="flex max-h-[85vh] w-full max-w-lg flex-col overflow-hidden rounded-xl bg-white shadow-xl" {...consentBox}>
                {/* 상단: 제목 + 크게 띄우는 요약 */}
                <header className="border-b border-slate-100 px-6 py-4" {...consentHandle}>
                  <h2 className="text-lg font-bold text-slate-800">{consent?.title}</h2>
                  {consent?.intro && (
                    <p className="mt-2 rounded-lg bg-emerald-50 px-3 py-2.5 text-sm leading-relaxed font-medium text-emerald-900">
                      {consent.intro}
                    </p>
                  )}
                </header>

                {/* 본문: 접는 전문 + 빨간 주의점 */}
                <div className="flex-1 overflow-y-auto px-6 py-4">
                  <button
                    type="button"
                    onClick={() => setTextOpen((v) => !v)}
                    aria-expanded={textOpen}
                    className="flex w-full items-center justify-between rounded-lg border border-slate-200 bg-slate-50 px-3 py-2.5 text-sm font-medium text-slate-700 hover:bg-slate-100"
                  >
                    <span>전체 전문 보기</span>
                    <svg viewBox="0 0 20 20" className={`h-4 w-4 shrink-0 text-slate-500 transition-transform ${textOpen ? 'rotate-180' : ''}`} aria-hidden="true">
                      <path fill="currentColor" d="M5.23 7.05a.75.75 0 0 1 1.06 0L10 9.3l3.7-2.25a.75.75 0 1 1 1.06 1.06l-4.23 2.87a.75.75 0 0 1-.78 0L4.94 8.11a.75.75 0 0 1 0-1.06Z" transform="translate(0 -2)" />
                    </svg>
                  </button>
                  {textOpen && (
                    <div className="mt-3 whitespace-pre-line rounded-lg border border-slate-100 bg-white px-4 py-3 text-sm leading-relaxed text-slate-700">
                      {consent?.text}
                    </div>
                  )}

                  {(consent?.caution_key || consent?.caution_text) && (
                    <section className="mt-4 rounded-lg border border-red-200 bg-red-50 px-4 py-3" aria-label={consent?.caution_key || '주의점'}>
                      {consent?.caution_key && <h3 className="text-sm font-bold text-red-700">⚠️ {consent.caution_key}</h3>}
                      {consent?.caution_text && (
                        <p className="mt-1 whitespace-pre-line text-sm leading-relaxed font-semibold text-red-600">{consent.caution_text}</p>
                      )}
                    </section>
                  )}

                  <p className="mt-3 text-xs text-slate-400">시행일: 2026년 12월 14일 / U-Fill (수업 프로젝트)</p>
                </div>

                {/* 하단 고정 버튼 */}
                <footer className="border-t border-slate-100 px-6 py-4">
                  <button className={buttonClass} onClick={agreeAndParse}>동의하고 계속하기</button>
                  <button
                    className="mt-2 w-full rounded-lg py-1.5 text-sm font-medium text-slate-500 hover:bg-slate-100"
                    onClick={() => setConsentOpen(false)}
                  >
                    닫기
                  </button>
                </footer>
              </div>
            </div>
          )}
        </>
      )}

      {state.loading && <Loading />}

      {step === 1 && doses && visits && (
        <div className="space-y-3">
          <ul className="space-y-1">
            {perFile.map((f) => (
              <li key={f.name} className="flex flex-wrap items-center gap-2 rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm">
                <span className="min-w-0 flex-1 truncate font-medium">{f.name}</span>
                {f.doses.length > 0 && (
                  <span className="rounded-full bg-emerald-100 px-2 py-0.5 text-xs font-semibold text-emerald-700">
                    처방조제정보 {f.doses.length}행
                  </span>
                )}
                {f.visits.length > 0 && (
                  <span className="rounded-full bg-sky-100 px-2 py-0.5 text-xs font-semibold text-sky-700">
                    기본진료내역 {f.visits.length}행
                  </span>
                )}
              </li>
            ))}
          </ul>
          <p className="text-sm text-slate-600">
            투약 {doses.length}행 · 진료 {visits.length}행을 찾았습니다.
            {parseSkipped > 0 && ` 표가 아닌 ${parseSkipped}줄은 건너뛰었습니다.`}
            {' '}틀린 칸을 고치고 저장하세요.
          </p>

          <div className="flex gap-2" role="tablist">
            <button
              role="tab"
              aria-selected={tab === 'doses'}
              onClick={() => { setTab('doses'); setGroupsPage(1) }}
              className={`rounded-full px-4 py-1.5 text-sm font-semibold ${tab === 'doses' ? 'bg-emerald-600 text-white' : 'bg-slate-100 text-slate-600 hover:bg-slate-200'}`}
            >
              투약 {doses.length}건
            </button>
            <button
              role="tab"
              aria-selected={tab === 'visits'}
              onClick={() => { setTab('visits'); setGroupsPage(1) }}
              className={`rounded-full px-4 py-1.5 text-sm font-semibold ${tab === 'visits' ? 'bg-emerald-600 text-white' : 'bg-slate-100 text-slate-600 hover:bg-slate-200'}`}
            >
              진료 {visits.length}건
            </button>
          </div>

          {groups.length > 0 && (
            <div className="space-y-2">
              <CountSelect perPage={groupsPerPage} onPerPage={(n) => { setGroupsPerPage(n); setGroupsPage(1) }} options={[5, 10, 20]} label="한 쪽에 보여줄 날짜 수" />
              <PageNav page={safeGroupPage} totalPages={groupPages} onPage={setGroupsPage} />
            </div>
          )}

          {tab === 'doses' && (
            <div className="space-y-4">
              {doses.length === 0 && <p className="text-sm text-slate-500">투약 표가 이 파일에 없습니다.</p>}
              {pageGroups.map(([date, rows]) => (
                <section key={date} className="space-y-2">
                  <h3 className="text-sm font-semibold text-slate-600">{prettyDate(date)} · {rows.length}건</h3>
                  {rows.map((r) => (
                    <RowEditor
                      key={r._i}
                      fields={DOSE_PDF_FIELDS}
                      row={{ ...r, _title: r.product_name || '(약품명 없음)', _badge: r.origin || null }}
                      onChange={(next) => editRow(doses, setDoses, r._i, next)}
                      onRemove={() => removeRow(doses, setDoses, r._i)}
                    />
                  ))}
                </section>
              ))}
            </div>
          )}

          {tab === 'visits' && (
            <div className="space-y-4">
              {visits.length === 0 && <p className="text-sm text-slate-500">진료 표가 이 파일에 없습니다.</p>}
              {pageGroups.map(([date, rows]) => (
                <section key={date} className="space-y-2">
                  <h3 className="text-sm font-semibold text-slate-600">{prettyDate(date)} · {rows.length}건</h3>
                  {rows.map((r) => (
                    <RowEditor
                      key={r._i}
                      fields={VISIT_PDF_FIELDS}
                      row={{ ...r, _title: `${r.disease_name || '(상병명 없음)'} · ${r.institution || ''}`, _badge: r.visit_type || null }}
                      onChange={(next) => editRow(visits, setVisits, r._i, next)}
                      onRemove={() => removeRow(visits, setVisits, r._i)}
                    />
                  ))}
                </section>
              ))}
            </div>
          )}

          <ErrorMessage error={state.error} />
          <p className="text-xs text-slate-500">
            민감정보 수집·이용 동의 완료 (v{consentedVersion})
          </p>
          {/* 저장 버튼 자리. 이 행이 화면 밖으로 나가면 아래 고정 바가 대신 보인다 */}
          <div ref={sentinelRef}>
            <div className="flex gap-2">
              <button className={buttonClass} onClick={save} disabled={state.loading || totalRows === 0}>
                저장 ({totalRows}행)
              </button>
              <button
                className="rounded px-3 py-2 text-sm text-slate-500 hover:bg-slate-100"
                onClick={reset}
              >
                다시 불러오기
              </button>
            </div>
          </div>
        </div>
      )}

      {/* 목록이 길 때 화면 하단에 붙는 저장 바. 인라인 버튼이 보이면 사라진다 */}
      {step === 1 && barVisible && (
        <div className="fixed inset-x-0 bottom-0 z-30 border-t border-slate-200 bg-white/95 shadow-[0_-2px_6px_rgba(0,0,0,0.08)] backdrop-blur">
          <div className="mx-auto flex max-w-3xl flex-wrap items-center gap-2 px-4 py-2">
            <p className="min-w-0 flex-1 truncate text-xs text-slate-500">
              {state.error ? <span className="font-bold text-red-600">{state.error.message}</span> : `투약 ${doses.length}행 · 진료 ${visits.length}행`}
            </p>
            <button className={buttonClass} onClick={save} disabled={state.loading || totalRows === 0}>
              저장 ({totalRows}행)
            </button>
          </div>
        </div>
      )}

      {step === 2 && result && (
        <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-4 text-sm">
          <p className="font-semibold">
            적용 {result.dose_items.length + result.visit_items.length}건 · 건너뜀{' '}
            {result.dose_duplicates.length + result.visit_duplicates.length + result.dose_skipped.length + result.visit_skipped.length}건
          </p>
          {/* 다른 파일을 올리려면 처음 단계로 돌아간다. 이미 내 정보 안에 있으므로 이동 링크는 필요 없다 */}
          <button className={buttonClass} onClick={reset}>다른 파일 가져오기</button>
        </div>
      )}
    </div>
  )
}