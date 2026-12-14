import { useEffect, useState } from 'react'
import { addMedication, findHumanDrugIds, listMedications } from '../../api'
import { MAX_DRUG_NAMES } from '../../constants/drugs'
import DrugNameLink from '../drug/DrugNameLink.jsx'
// 약 봉투 화면(소휘님)의 '내 약 목록에 추가'와 같은 값·같은 비교 (가져다 쓰기만 함)
import { fromInput, sameKey, toInput, toMedication } from '../envelope/drugFields.js'

function todayKey() {
  const now = new Date()
  return `${now.getFullYear()}${String(now.getMonth() + 1).padStart(2, '0')}${String(now.getDate()).padStart(2, '0')}`
}

// 체크한 약을 내 정보(내 약 목록)에 넣는다. 약 봉투 화면과 같은 기준: 약 이름·하루 횟수가 있어야 넣고(일수는 없어도 됨),
// 조제일자는 사진에서 읽은 날짜 → 못 읽었으면 오늘(바꿀 수 있음), 이미 내 정보에 있는 약은 한 번 묻는다
function AddToMine({ items, readDate, added, onAdded }) {
  const [date, setDate] = useState(readDate ?? todayKey())
  const [state, setState] = useState({ phase: 'idle' }) // idle | busy | dup | done
  const picked = items.filter((it) => it.checked && it.name.trim())
  const rows = picked.map((it) => ({
    key: it.key,
    name: (it.linkName ?? it.name).trim(),
    amount: it.drug.amount,
    unit: it.drug.unit ?? (it.linkName ? it.drug.suggestion_units?.[it.linkName] : null) ?? null,
    times_per_day: it.drug.times_per_day,
    days: it.drug.days,
    timing: it.drug.timing,
  }))
  const ready = rows.filter((r) => r.times_per_day)
  const noTimes = rows.filter((r) => !r.times_per_day)

  async function add(targets) {
    setState({ phase: 'busy' })
    const failed = []
    for (const r of targets) {
      try {
        await addMedication(toMedication(r, date))
      } catch {
        failed.push(r.name)
      }
    }
    const count = targets.length - failed.length
    if (count) onAdded?.()
    const skipped = noTimes.length ? ` 하루 횟수를 읽지 못해 뺀 약: ${noTimes.map((r) => r.name).join(', ')}.` : ''
    setState({
      phase: 'done',
      message: (failed.length ? `${count}개를 넣었어요. 넣지 못한 약: ${failed.join(', ')}.` : `${count}개를 내 정보에 넣었어요.`) + skipped,
    })
  }

  async function start() {
    if (!ready.length) return
    setState({ phase: 'busy' })
    try {
      const { items: mine } = await listMedications()
      const have = new Set(mine.flatMap((m) => [m.drug_name, m.product_name]).filter(Boolean).map(sameKey))
      const dups = ready.filter((r) => have.has(sameKey(r.name)))
      if (dups.length) setState({ phase: 'dup', dups })
      else await add(ready)
    } catch (error) {
      setState({ phase: 'idle', error: error.message ?? '내 정보를 불러오지 못했어요.' })
    }
  }

  // 예전에 이 카드에서 넣었으면 (대화 기록) 다시 넣지 않게 알린다
  if (added && state.phase === 'idle') return <p className="text-xs text-emerald-700">이 사진의 약을 내 정보에 넣었어요. &lsquo;내 정보&rsquo;에서 볼 수 있어요.</p>
  if (state.phase === 'done') return <p className="text-xs text-emerald-700">{state.message} &lsquo;내 정보&rsquo;에서 볼 수 있어요.</p>
  if (state.phase === 'dup') {
    return (
      <div className="space-y-1.5 rounded-xl border border-amber-200 bg-amber-50/60 p-2.5 text-xs text-amber-900">
        <p>이미 내 정보에 있는 약이에요: {state.dups.map((r) => r.name).join(', ')}</p>
        <div className="flex flex-wrap gap-1.5">
          <button type="button" onClick={() => setState({ phase: 'idle' })} className="rounded-full border border-slate-300 bg-white px-2.5 py-0.5 text-slate-600">
            취소
          </button>
          <button type="button" onClick={() => add(ready.filter((r) => !state.dups.some((d) => d.key === r.key)))} className="rounded-full bg-emerald-600 px-2.5 py-0.5 font-medium text-white">
            겹치는 약 빼고 넣기
          </button>
          <button type="button" onClick={() => add(ready)} className="rounded-full bg-emerald-600 px-2.5 py-0.5 font-medium text-white">
            그래도 모두 넣기
          </button>
        </div>
      </div>
    )
  }
  return (
    <div className="space-y-1">
      <div className="flex flex-wrap items-center gap-2 text-xs text-slate-600">
        <label className="flex items-center gap-1">
          조제일자
          <input
            type="date"
            value={toInput(date)}
            onChange={(e) => e.target.value && setDate(fromInput(e.target.value))}
            className="rounded border border-slate-300 bg-white px-1.5 py-0.5"
          />
        </label>
        <span className="text-slate-400">{readDate && date === readDate ? '봉투에서 읽은 날짜' : readDate ? '직접 고친 날짜' : '봉투에서 읽지 못해 오늘 날짜예요. 맞는지 확인해 주세요'}</span>
      </div>
      <button
        type="button"
        disabled={state.phase === 'busy' || !ready.length}
        onClick={start}
        className="w-full rounded-xl border border-emerald-600 bg-white py-2 text-sm font-medium text-emerald-700 hover:bg-emerald-50 disabled:border-slate-200 disabled:text-slate-400"
      >
        {state.phase === 'busy'
          ? '넣는 중…'
          : ready.length
            ? `${ready.length}개 약을 내 정보에 추가`
            : picked.length
              ? '하루 횟수를 읽은 약이 없어 넣을 수 없어요'
              : '넣을 약을 골라 주세요'}
      </button>
      {ready.length > 0 && noTimes.length > 0 && (
        <p className="text-xs text-amber-700">하루 횟수를 읽지 못한 약은 빼고 넣어요: {noTimes.map((r) => r.name).join(', ')}</p>
      )}
      {state.error && <p className="text-xs text-red-600">{state.error}</p>}
    </div>
  )
}

// 사진에서 찾은 약 이름을 사용자가 확인하는 카드.
// 실제 약 이름으로 확인된 것은 미리 체크하고, 확인 못 한 것(OCR이 잘못 읽었을 수 있음)은 체크하지 않는다.
// 이름을 고치거나 '혹시 이 약?'을 누를 수 있다. 확인한 이름만 질문에 넣는다 (잘못 읽은 이름으로 답하지 않도록).
function toItem(drug, i) {
  return {
    key: i,
    // 흐린 글자('?')로 읽은 이름은 질문에 넣지 않는다 — 고치거나 제안을 골라야 체크된다
    name: drug.unclear ? '' : (drug.ask_name ?? drug.text),
    checked: drug.confirmed,
    confirmed: drug.confirmed,
    source: drug.source,
    text: drug.text,
    unclear: drug.unclear,
    // '혹시 이 약인가요?' 후보 (약 봉투 분석과 같은 제안, 최대 3개)
    suggestions: drug.suggestions?.length ? drug.suggestions : drug.suggestion ? [drug.suggestion] : [],
    editing: false,
    // 약 상세 창을 찾을 이름: 확인된 제품명, 또는 '혹시 이 약인가요?'에서 고른 이름. 직접 고친 이름은 찾지 않는다
    linkName: drug.confirmed ? drug.name : null,
    drug, // 복용방법 (약 봉투 분석에서 읽은 값)
  }
}

// 복용방법 한 줄: '1회 1정 · 하루 3번 · 7일 · 식후 30분' (약 봉투 화면과 같은 모양). 읽지 못한 값은 빼고,
// 흐린 글자라 지운 값은 '읽지 못했어요'. 단위를 모를 때 고른 제안 이름이 있으면 그 이름의 제형 단위로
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

function Row({ item, disabled, onChange, drugId }) {
  const set = (patch) => onChange({ ...item, ...patch })
  const dosage = dosageText(item.drug, item.linkName)
  return (
    <li className={`rounded-xl border p-2.5 ${item.confirmed ? 'border-emerald-200 bg-emerald-50/60' : 'border-amber-200 bg-amber-50/60'}`}>
      <div className="flex items-center gap-2">
        <input
          type="checkbox"
          checked={item.checked}
          disabled={disabled || !item.name.trim()}
          onChange={(e) => set({ checked: e.target.checked })}
          className="h-4 w-4 accent-emerald-600"
          aria-label={`${item.name} 선택`}
        />
        {item.editing ? (
          <input
            autoFocus
            value={item.name}
            onChange={(e) => set({ name: e.target.value })}
            onBlur={() => set({ editing: false, checked: !!item.name.trim(), linkName: null })}
            onKeyDown={(e) => e.key === 'Enter' && !e.nativeEvent.isComposing && e.currentTarget.blur()}
            className="min-w-0 flex-1 rounded-md border border-slate-300 bg-white px-2 py-0.5 text-sm outline-none focus:border-emerald-400"
          />
        ) : (
          <span className="min-w-0 flex-1 truncate text-sm font-medium text-slate-800">
            {item.name ? (
              // 우리 약 데이터에 있는 약이면 이름을 누르면 상세 창 (채팅에서는 '크게 보기' 없이)
              <DrugNameLink id={drugId} fullLink={false}>
                {item.name}
              </DrugNameLink>
            ) : (
              <span className="text-slate-400">글자가 흐려서 읽을 수 없어요</span>
            )}
          </span>
        )}
        {item.confirmed ? (
          <span className="shrink-0 rounded bg-emerald-600 px-1.5 py-0.5 text-[10px] font-semibold text-white">{item.source ?? '확인됨'}</span>
        ) : (
          <span className="shrink-0 rounded bg-amber-500 px-1.5 py-0.5 text-[10px] font-semibold text-white">확인 필요</span>
        )}
        {!disabled && !item.editing && (
          <button type="button" onClick={() => set({ editing: true })} className="shrink-0 text-xs text-slate-400 hover:text-slate-700">
            고치기
          </button>
        )}
      </div>
      {dosage && <p className="mt-1 pl-6 text-xs text-slate-600">{dosage}</p>}
      {!item.confirmed && (
        <p className="mt-1 pl-6 text-xs text-amber-800">
          {item.unclear
            ? <>사진에서 읽힌 글자: &lsquo;{item.text}&rsquo; (?는 흐린 글자). 사진과 비교해 이름을 고치거나 아래에서 골라 주세요.</>
            : <>사진에서 &lsquo;{item.text}&rsquo;(으)로 읽었는데 같은 이름의 약을 찾지 못했어요. 이름이 맞는지 확인해 주세요.</>}
          {!disabled && item.suggestions.map((s) => (
            <button
              key={s}
              type="button"
              onClick={() => set({ name: s, checked: true, linkName: s })}
              className={`ml-1 mt-1 rounded-full border px-2 py-0.5 font-medium hover:bg-emerald-50 ${item.name === s ? 'border-emerald-500 bg-emerald-100 text-emerald-900' : 'border-emerald-300 bg-white text-emerald-800'}`}
            >
              혹시 {s}?
            </button>
          ))}
        </p>
      )}
    </li>
  )
}

export default function PhotoConfirm({ photo, onAsk, onAdded }) {
  const [items, setItems] = useState(() => photo.drugs.map(toItem))
  const disabled = photo.used || !onAsk
  const picked = items.filter((it) => it.checked && it.name.trim()).map((it) => it.name.trim())
  const tooMany = picked.length > MAX_DRUG_NAMES

  // 약 이름 → 우리 약 번호 (이름을 누르면 상세 창). 못 찾은 이름은 null로 기억해 다시 묻지 않는다
  const [drugIds, setDrugIds] = useState({})
  const missing = [...new Set(items.map((it) => it.linkName).filter(Boolean))].filter((n) => !(n in drugIds))
  const missingKey = missing.length ? JSON.stringify(missing) : ''
  useEffect(() => {
    if (!missingKey) return
    const names = JSON.parse(missingKey)
    findHumanDrugIds(names)
      .then((body) => setDrugIds((m) => ({ ...m, ...Object.fromEntries(names.map((n) => [n, body.ids[n] ?? null])) })))
      .catch(() => {}) // 실패하면 링크 없이 이름만
  }, [missingKey])

  if (!photo.drugs.length) {
    return (
      <p className="text-sm text-slate-700">
        사진에서 약 이름을 찾지 못했어요. 약 이름이 잘 보이게 다시 찍어 주시거나, 약 이름을 직접 입력해 주세요.
      </p>
    )
  }

  return (
    <div className="space-y-2">
      <p className="text-sm text-slate-700">사진에서 이 약들을 찾았어요. 맞는 약만 골라 주세요.</p>
      <ul className="space-y-1.5">
        {items.map((it) => (
          <Row key={it.key} item={it} drugId={it.linkName ? drugIds[it.linkName] : null} disabled={disabled} onChange={(next) => setItems((prev) => prev.map((p) => (p.key === next.key ? next : p)))} />
        ))}
      </ul>
      {photo.used ? (
        <p className="text-xs text-slate-400">이 약들로 질문했어요.</p>
      ) : (
        <button
          type="button"
          disabled={disabled || !picked.length || tooMany}
          onClick={() => onAsk(picked)}
          className="w-full rounded-xl bg-emerald-600 py-2 text-sm font-medium text-white hover:bg-emerald-700 disabled:bg-slate-200 disabled:text-slate-400"
        >
          {tooMany
            ? `한 번에 ${MAX_DRUG_NAMES}개까지 물을 수 있어요 (지금 ${picked.length}개 — 체크를 몇 개 풀어 주세요)`
            : picked.length
              ? `${picked.length}개 약으로 질문하기`
              : '질문할 약을 골라 주세요'}
        </button>
      )}
      <AddToMine items={items} readDate={photo.dispense_date ?? null} added={photo.added} onAdded={onAdded} />
    </div>
  )
}
