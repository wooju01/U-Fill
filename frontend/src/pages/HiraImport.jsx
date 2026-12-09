import { useState } from 'react'
import { Link } from 'react-router-dom'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { FIELDS, hiraFileToRows, importHiraRows } from '../api'
import { ROUTES } from '../constants/routes.js'
import { buttonClass, inputClass } from '../styles/classes.js'

export default function HiraImport() {
  const [file, setFile] = useState(null)
  const [birthdate, setBirthdate] = useState('')
  const [rows, setRows] = useState(null)
  const [result, setResult] = useState(null)
  const [state, setState] = useState({ error: null, loading: false, step: '' })

  async function parse(e) {
    e.preventDefault()
    setState({ error: null, loading: true, step: 'parsing' })
    setResult(null)
    try {
      setRows(await hiraFileToRows(file, birthdate))
      setState({ error: null, loading: false, step: '' })
    } catch (error) {
      setState({ error, loading: false, step: '' })
    }
  }

  function editCell(i, key, value) {
    setRows((rs) => rs.map((r, j) => (j === i ? { ...r, [key]: value } : r)))
  }

  function removeRow(i) {
    setRows((rs) => rs.filter((_, j) => j !== i))
  }

  async function save() {
    const empty = rows.map((r, i) => (r.product_name.trim() ? -1 : i + 1)).filter((i) => i > 0)
    if (empty.length) {
      setState({ error: new Error(`${empty.join(', ')}행의 제품명을 입력하세요.`), loading: false, step: '' })
      return
    }
    setState({ error: null, loading: true, step: 'saving' })
    try {
      const data = await importHiraRows(rows)
      setResult(data)
      setRows(null)
      setState({ error: null, loading: false, step: '' })
    } catch (error) {
      setState({ error, loading: false, step: '' })
    }
  }

  return (
    <div className="space-y-6">
      <PageTitle feature="F01">심평원 약 가져오기</PageTitle>

      <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-4 text-sm">
        <p className="font-semibold">엑셀 받는 법</p>
        <ol className="list-inside list-decimal space-y-1 text-slate-600">
          <li>
            <a href="https://www.hira.or.kr" target="_blank" rel="noreferrer" className="text-emerald-700 underline">
              건강보험심사평가원
            </a>
            홈페이지 또는 건강e음 앱에서 ‘내가 먹는 약 한눈에’를 엽니다.
          </li>
          <li>본인인증 뒤 최근 1년 투약내역 엑셀(.xls)을 내려받습니다.</li>
          <li>내려받은 파일을 아래에 올리고 파일 비밀번호(생년월일 8자리)를 입력합니다.</li>
        </ol>
        <p className="text-slate-500">
          파일과 생년월일은 이 브라우저에서만 쓰고 서버로 보내지 않습니다. 서버에는 표의 11개 항목만 저장됩니다.
        </p>
        <p className="text-red-600">
          비정상적인 용도로 사용 시 접속 IP가 차단될 수 있으며 법적 제재를 받을 수 있습니다.
          비정상적인 용도 시도에 대해 U-Fill은 책임지지 않습니다.
        </p>
      </div>

      {!rows && (
        <form onSubmit={parse} className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
          <input
            type="file"
            accept=".xls,.xlsx"
            required
            onChange={(e) => setFile(e.target.files[0])}
            className="block text-sm"
          />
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
          <button className={buttonClass} disabled={!file || state.loading}>불러오기</button>
        </form>
      )}

      {state.loading && <Loading />}

      {rows && (
        <div className="space-y-3">
          <p className="text-sm text-slate-600">
            {rows.length}행을 찾았습니다. 틀린 칸을 고치고 저장하세요. 제품명이 빈 행은 저장되지 않습니다.
          </p>
          <div className="overflow-x-auto rounded-lg border border-slate-200 bg-white">
            <table className="min-w-max border-collapse text-sm">
              <thead>
                <tr className="bg-slate-50">
                  {FIELDS.map((f) => (
                    <th key={f.key} className="border-b border-slate-200 px-2 py-1 text-left font-semibold">
                      {f.label}
                    </th>
                  ))}
                  <th className="border-b border-slate-200 px-2 py-1" />
                </tr>
              </thead>
              <tbody>
                {rows.map((row, i) => (
                  <tr key={i} className="border-b border-slate-100">
                    {FIELDS.map((f) => (
                      <td key={f.key} className="px-1 py-1">
                        <input
                          className={`${inputClass} w-32 ${f.key === 'product_name' && !row.product_name.trim() ? 'border-red-400' : ''}`}
                          value={row[f.key]}
                          onChange={(e) => editCell(i, f.key, e.target.value)}
                        />
                      </td>
                    ))}
                    <td className="px-1 py-1">
                      <button
                        onClick={() => removeRow(i)}
                        className="rounded px-2 py-1 text-slate-400 hover:bg-slate-100"
                        aria-label={`${i + 1}행 삭제`}
                      >
                        ✕
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <ErrorMessage error={state.error} />
          <div className="flex gap-2">
            <button className={buttonClass} onClick={save} disabled={state.loading}>저장</button>
            <button
              className="rounded px-3 py-2 text-sm text-slate-500 hover:bg-slate-100"
              onClick={() => setRows(null)}
            >
              다시 불러오기
            </button>
          </div>
        </div>
      )}

      {result && (
        <div className="space-y-2 rounded-lg border border-slate-200 bg-white p-4 text-sm">
          <p className="font-semibold">등록 {result.items.length}건</p>
          {result.duplicates.length > 0 && (
            <>
              <p className="font-semibold">이미 있어 건너뜀 {result.duplicates.length}건</p>
              <ul className="list-inside list-disc text-slate-600">
                {result.duplicates.map((n) => (
                  <li key={n}>{n}</li>
                ))}
              </ul>
            </>
          )}
          {result.skipped.length > 0 && (
            <p className="text-slate-500">제품명이 빈 {result.skipped.length}행은 저장하지 않았습니다.</p>
          )}
          <Link to={ROUTES.medications} className="text-emerald-700 underline">내 약 목록에서 확인하기</Link>
        </div>
      )}
    </div>
  )
}
