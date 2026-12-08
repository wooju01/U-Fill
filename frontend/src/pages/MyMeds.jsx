import { useState } from 'react'
import { useApi } from '../hooks/useApi.js'
import { ErrorMessage, Loading, PageTitle } from '../components/common/Status.jsx'
import { addMyMed, listMyMeds, searchDrugs } from '../api'
import { TIME_SLOTS } from '../constants/drugs.js'
import { buttonClass, inputClass } from '../styles/classes.js'

export default function MyMeds() {
  const meds = useApi(listMyMeds)
  const drugs = useApi(() => searchDrugs('human'))
  const [form, setForm] = useState({ drug_id: '', time_slots: ['아침'], memo: '' })
  const [error, setError] = useState(null)

  function toggleSlot(slot) {
    setForm((f) => ({
      ...f,
      time_slots: f.time_slots.includes(slot) ? f.time_slots.filter((s) => s !== slot) : [...f.time_slots, slot],
    }))
  }

  async function submit(e) {
    e.preventDefault()
    setError(null)
    try {
      await addMyMed({ drug_id: Number(form.drug_id), time_slots: form.time_slots, memo: form.memo || null })
      meds.reload()
    } catch (err) {
      setError(err)
    }
  }

  return (
    <div className="space-y-6">
      <PageTitle feature="F01">내 약 목록</PageTitle>

      {meds.loading && <Loading />}
      <ErrorMessage error={meds.error} />
      <ul className="space-y-2">
        {meds.data?.items.map((m) => (
          <li key={m.id} className="rounded-lg border border-slate-200 bg-white p-4 text-sm">
            <p className="font-semibold">{m.drug_name}</p>
            <p className="text-slate-500">{m.time_slots.join(' · ')} {m.memo && `· ${m.memo}`}</p>
          </li>
        ))}
      </ul>

      <form onSubmit={submit} className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
        <h2 className="font-semibold">약 추가</h2>
        <select className={`${inputClass} w-full`} value={form.drug_id} required
          onChange={(e) => setForm({ ...form, drug_id: e.target.value })}>
          <option value="">약을 고르세요</option>
          {drugs.data?.items.map((d) => <option key={d.id} value={d.id}>{d.product_name}</option>)}
        </select>
        <div className="flex gap-3 text-sm">
          {TIME_SLOTS.map((slot) => (
            <label key={slot} className="flex items-center gap-1">
              <input type="checkbox" checked={form.time_slots.includes(slot)} onChange={() => toggleSlot(slot)} />
              {slot}
            </label>
          ))}
        </div>
        <input className={`${inputClass} w-full`} placeholder="메모 (선택)" value={form.memo}
          onChange={(e) => setForm({ ...form, memo: e.target.value })} />
        <ErrorMessage error={error} />
        <button className={buttonClass}>추가</button>
      </form>
    </div>
  )
}
