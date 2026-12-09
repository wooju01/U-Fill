import { useState } from 'react'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { buildSchedule, listMedications } from '../api'
import { TIME_SLOTS } from '../constants/drugs.js'
import { buttonClass, inputClass } from '../styles/classes.js'

const emptyRow = () => ({ drug_name: '', time_slots: ['아침'], dose: '' })

export default function Schedule() {
  const [rows, setRows] = useState([emptyRow()])
  const [state, setState] = useState({ data: null, error: null, loading: false })

  const update = (i, patch) => setRows((r) => r.map((row, j) => (j === i ? { ...row, ...patch } : row)))
  const toggleSlot = (i, slot) => {
    const slots = rows[i].time_slots
    update(i, { time_slots: slots.includes(slot) ? slots.filter((s) => s !== slot) : [...slots, slot] })
  }

  // 내 약 목록(F01)으로 입력 칸 채우기
  async function fillFromMedications() {
    const res = await listMedications()
    setRows(res.items.map((m) => ({ drug_name: m.drug_name, time_slots: m.time_slots, dose: '' })))
  }

  async function submit(e) {
    e.preventDefault()
    setState({ data: null, error: null, loading: true })
    try {
      const items = rows.map((r) => ({ ...r, dose: r.dose || null }))
      setState({ data: await buildSchedule(items), error: null, loading: false })
    } catch (error) {
      setState({ data: null, error, loading: false })
    }
  }

  return (
    <div className="space-y-4">
      <PageTitle feature="F11">내 하루 일정</PageTitle>
      <p className="text-sm text-slate-500">입력한 처방대로 시간대별로 정리만 합니다. 복용 방법을 바꾸거나 추천하지 않습니다.</p>
      <form onSubmit={submit} className="space-y-3">
        {rows.map((row, i) => (
          <div key={i} className="flex flex-wrap items-center gap-2 rounded-lg border border-slate-200 bg-white p-3 text-sm">
            <input className={inputClass} placeholder="약 이름" required value={row.drug_name}
              onChange={(e) => update(i, { drug_name: e.target.value })} />
            <input className={`${inputClass} w-24`} placeholder="용량" value={row.dose}
              onChange={(e) => update(i, { dose: e.target.value })} />
            {TIME_SLOTS.map((slot) => (
              <label key={slot} className="flex items-center gap-1">
                <input type="checkbox" checked={row.time_slots.includes(slot)} onChange={() => toggleSlot(i, slot)} />
                {slot}
              </label>
            ))}
          </div>
        ))}
        <div className="flex gap-2">
          <button type="button" className="text-sm text-emerald-700" onClick={() => setRows([...rows, emptyRow()])}>+ 약 추가</button>
          <button type="button" className="text-sm text-emerald-700" onClick={fillFromMedications}>내 약 목록으로 채우기</button>
        </div>
        <button className={buttonClass}>일정 정리</button>
      </form>

      {state.loading && <Loading />}
      <ErrorMessage error={state.error} />
      {state.data && (
        <div className="grid gap-3 sm:grid-cols-4">
          {state.data.slots.map((s) => (
            <div key={s.time_slot} className="rounded-lg border border-slate-200 bg-white p-3 text-sm">
              <p className="mb-1 font-semibold">{s.time_slot}</p>
              {s.entries.length === 0 && <p className="text-slate-400">없음</p>}
              {s.entries.map((e, i) => <p key={i}>{e.drug_name} {e.dose && `(${e.dose})`}</p>)}
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
