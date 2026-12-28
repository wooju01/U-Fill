import { useEffect, useState } from 'react'
import { addMedication, findHumanDrugIds, listMedications } from '../../api'
import { checkEnvelopeName } from '../../api/ocr.js'
import { MAX_DRUG_NAMES } from '../../constants/drugs'
// 약 봉투 화면과 같은 '수정' 칸·복용방법 표시·'내 약 목록에 추가' 값
import DrugName, { Unread } from '../envelope/DrugName.jsx'
import { useDialog } from '../envelope/dialog.jsx'
import DrugEditor from '../envelope/DrugEditor.jsx'
import { LOOKUP_FAILED_NOTE, MISSING_NOTE, applyEdit, canEditName, dosageText, fromInput, isConfirmed, isFound, linkName, sameKey, toInput, toMedication } from '../envelope/drugFields.js'

function todayKey() {
  const now = new Date()
  return `${now.getFullYear()}${String(now.getMonth() + 1).padStart(2, '0')}${String(now.getDate()).padStart(2, '0')}`
}

// 체크한 약을 내 정보(내 약 목록)에 넣는다. 약 봉투 화면과 같은 기준: 약 이름·하루 횟수가 있어야 넣고(일수는 없어도 됨),
// 조제일자는 사진에서 읽은 날짜 → 못 읽었으면 오늘(바꿀 수 있음), 이미 내 정보에 있는 약은 한 번 묻는다
function AddToMine({ items, readDate, added, onAdded }) {
  const [date, setDate] = useState(readDate ?? todayKey())
  const [dateEdited, setDateEdited] = useState(false)
  const [ask, dialog] = useDialog()
  const [state, setState] = useState({ phase: 'idle' }) // idle | busy | dup | done
  // 약 데이터에서 확인된 약(제안을 고른 것 포함)만 넣는다. 확인 안 된 약은 알려 주고 뺀다 (사용자 결정, 약 봉투 화면과 같음)
  const checkedItems = items.filter((it) => it.checked && it.name.trim() && isFound(it.drug, it.chosen))
  const picked = checkedItems.filter((it) => isConfirmed(it.drug, it.chosen))
  const unconfirmed = checkedItems.filter((it) => !picked.includes(it))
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
    const left = unconfirmed.length ? ` 약 데이터에서 확인되지 않아 뺀 약: ${unconfirmed.map((it) => it.name).join(', ')}.` : ''
    setState({
      phase: 'done',
      message: (failed.length ? `${count}개를 넣었어요. 넣지 못한 약: ${failed.join(', ')}.` : `${count}개를 내 정보에 넣었어요.`) + skipped + left,
    })
  }

  async function start() {
    if (!ready.length) return
    // 조제일자를 못 읽어 오늘 날짜를 넣었으면 맞는지 한 번 묻는다 (약 봉투 화면과 같음)
    if (!readDate && !dateEdited) {
      const pick = await ask(`조제일자를 봉투에서 읽지 못해 오늘(${toInput(date)})로 넣었어요. 이 날짜로 추가할까요?`, [
        { label: '날짜 바꾸기', value: 'change' },
        { label: '이대로 추가', tone: 'primary', value: 'ok' },
      ])
      if (pick !== 'ok') return
    }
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
      {dialog}
      <div className="flex flex-wrap items-center gap-2 text-xs text-slate-600">
        <label className="flex items-center gap-1">
          조제일자
          <input
            type="date"
            value={toInput(date)}
            onChange={(e) => {
              if (!e.target.value) return
              setDate(fromInput(e.target.value))
              setDateEdited(true)
            }}
            className="rounded border border-slate-300 bg-white px-1.5 py-0.5"
          />
        </label>
        <span className="text-slate-400">({dateEdited ? '직접 고름' : readDate ? '봉투에서 읽음' : '봉투에서 못 읽어 오늘 날짜'})</span>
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
              ? "하루 횟수가 없어요. '수정'에서 골라 주세요"
              : unconfirmed.length
                ? '약 데이터에서 확인된 약만 넣을 수 있어요'
                : '넣을 약을 골라 주세요'}
      </button>
      {ready.length > 0 && noTimes.length > 0 && (
        <p className="text-xs text-amber-700">하루 횟수가 없는 약은 빼고 넣어요 (&lsquo;수정&rsquo;에서 고를 수 있어요): {noTimes.map((r) => r.name).join(', ')}</p>
      )}
      {unconfirmed.length > 0 && (
        <p className="text-xs text-amber-700">약 데이터에서 확인되지 않은 약은 빼고 넣어요 (제안을 고르거나 &lsquo;수정&rsquo;에서 이름을 고쳐 주세요): {unconfirmed.map((it) => it.name).join(', ')}</p>
      )}
      {state.error && <p className="text-xs text-red-600">{state.error}</p>}
    </div>
  )
}

// 사진에서 찾은 약 이름을 사용자가 확인하는 카드. 표시·'수정'·다시 찾기는 약 봉투 화면과 같다 (사용자 결정).
// 실제 약 이름으로 확인된 것은 미리 체크하고, 확인 못 한 것(OCR이 잘못 읽었을 수 있음)은 체크하지 않는다.
// 확인한 이름만 질문에 넣는다 (잘못 읽은 이름으로 답하지 않도록).
function toItem(photo, i) {
  return {
    key: i,
    photo,
    // 채팅 사진 응답 → 약 봉투 분석 결과와 같은 모양 (같은 함수로 보여 주고 고치려고)
    original: {
      ...photo,
      name: photo.unclear ? null : photo.confirmed ? photo.name : photo.text.replace(/…$/, ''),
      read_text: photo.text,
      verified: photo.confirmed,
      suggestions: photo.suggestions?.length ? photo.suggestions : photo.suggestion ? [photo.suggestion] : [],
    },
    checked: photo.confirmed,
    chosen: null, // '혹시 이 약인가요?'에서 고른 이름
    edit: null, // '수정'으로 고친 칸
    check: null, // 직접 고친 이름으로 다시 찾은 결과 {name, status: 'loading'|'done'|'error', result}
  }
}

// 화면·질문·'내 정보에 추가'가 쓰는 지금 값
function viewOf(item) {
  const drug = applyEdit(item.original, item.edit, item.check)
  const read = drug.name ? `${drug.name}${drug.truncated ? '…' : ''}` : ''
  return {
    key: item.key,
    checked: item.checked,
    drug,
    chosen: item.chosen,
    // 흐린 글자('?')로 읽은 이름은 비운다 — 고치거나 제안을 골라야 질문에 넣는다
    name: item.chosen ?? (drug.verified && !drug.edited ? (item.photo.ask_name ?? read) : read),
    // 약 상세 창을 찾을 이름: 고른 이름, 아니면 약 데이터에 똑같이 있는 이름
    linkName: linkName(drug, item.chosen),
  }
}

function Row({ item, canEdit, onChange, onRecheck, drugId }) {
  const [editing, setEditing] = useState(false)
  const view = viewOf(item)
  const { drug, chosen, name } = view
  // 약 데이터에서 못 찾은 글자는 고를 수 없다 (이름을 고쳐 찾으면 고를 수 있음)
  const selectable = canEdit && !!name && isFound(drug, chosen)
  const set = (patch) => onChange(item.key, patch)
  // 화면에 보이는 이름으로 다시 찾은 것만
  const check = item.check?.name === drug.name ? item.check : null
  function save(values) {
    setEditing(false)
    const next = values.name?.trim()
    // 복용방법만 고쳤으면 체크·고른 이름은 그대로 둔다
    if (next === undefined || next === (drug.name ?? '').trim()) {
      set({ edit: values })
      return
    }
    const back = next === (item.original.name ?? '').trim()
    set({ edit: values, chosen: null, checked: true, check: null })
    // 이름을 실제로 바꿨으면 약 데이터를 다시 찾는다. 있으면 '찾은 약'으로 올라간다 (약 봉투 화면과 같음)
    if (!back) onRecheck(item.key, next)
  }

  return (
    <li className={`rounded-xl border p-2.5 ${drug.verified || chosen ? 'border-emerald-200 bg-emerald-50/60' : 'border-amber-200 bg-amber-50/60'}`}>
      <div className="flex items-start gap-2 text-sm">
        <input
          type="checkbox"
          checked={item.checked && isFound(drug, chosen)}
          disabled={!selectable}
          onChange={(e) => set({ checked: e.target.checked })}
          className="mt-0.5 h-4 w-4 shrink-0 accent-emerald-600"
          aria-label={`${name} 선택`}
        />
        <div className="min-w-0 flex-1 space-y-1">
          <DrugName
            // 카드에서 더는 고칠 수 없으면 제안 버튼도 숨긴다
            drug={canEdit ? drug : { ...drug, suggestions: [] }}
            chosen={chosen}
            // 고른 버튼을 다시 누르면 선택을 취소한다
            onChoose={(s) => set({ chosen: s, checked: !!s })}
            drugId={drugId}
            check={check}
            onRecheck={() => onRecheck(item.key, drug.name)}
            fullLink={false}
            verifiedText={!drug.edited && item.photo.source && item.photo.source !== '우리 약 정보' ? `${item.photo.source}에 있어요` : undefined}
          />
          {/* 약 상자·처방전 사진이나 예전에 저장된 카드는 허가 목록 확인 결과가 없다 */}
          {name && !chosen && !drug.verified && !drug.edited && !drug.not_found && !drug.cancelled && !drug.lookup_failed && !drug.suggestions.length && (
            <p className="text-xs text-amber-800">같은 이름의 약을 찾지 못했어요. 이름이 맞는지 확인해 주세요.</p>
          )}
          <p className="text-xs text-slate-600">복용방법: {dosageText(drug, chosen) ?? <Unread />}</p>
        </div>
        {canEdit && !editing && (
          <button type="button" onClick={() => setEditing(true)} className="shrink-0 whitespace-nowrap rounded border border-slate-300 bg-white px-2 py-1 text-xs text-slate-600 hover:bg-slate-50">
            수정
          </button>
        )}
      </div>
      {editing && (
        <div className="mt-2">
          <DrugEditor drug={drug} chosen={chosen} nameEditable={canEditName(item.original)} onSave={save} onCancel={() => setEditing(false)} />
        </div>
      )}
    </li>
  )
}

export default function PhotoConfirm({ photo, onAsk, onAdded }) {
  const [items, setItems] = useState(() => photo.drugs.map(toItem))
  const disabled = photo.used || !onAsk
  const views = items.map(viewOf)
  // 질문한 뒤에도 내 정보에 넣기 전이면 체크(넣을 약 고르기)와 복용방법을 고칠 수 있게 둔다 (사용자 결정)
  const canEdit = !disabled || !photo.added
  // 못 찾은 글자로는 질문하지 않는다 (사용자 결정: 잘못 읽은 이름으로 엉뚱한 답이 나오지 않게)
  const picked = views.filter((v) => v.checked && v.name.trim() && isFound(v.drug, v.chosen)).map((v) => v.name.trim())
  // DB나 식약처에서 찾은 약. 못 찾은 글자는 보여 주지 않는다 (사용자 결정, 약 봉투 화면과 같음)
  const found = items.filter((it, i) => isFound(it.original, it.chosen) || isFound(views[i].drug, views[i].chosen))
  const lookupFailed = items.some((it) => !found.includes(it) && it.original.lookup_failed)
  const tooMany = picked.length > MAX_DRUG_NAMES

  // 약 이름 → 우리 약 번호 (이름을 누르면 상세 창). 못 찾은 이름은 null로 기억해 다시 묻지 않는다
  const [drugIds, setDrugIds] = useState({})
  const missing = [...new Set(views.map((v) => v.linkName).filter(Boolean))].filter((n) => !(n in drugIds))
  const missingKey = missing.length ? JSON.stringify(missing) : ''
  useEffect(() => {
    if (!missingKey) return
    const names = JSON.parse(missingKey)
    findHumanDrugIds(names)
      .then((body) => setDrugIds((m) => ({ ...m, ...Object.fromEntries(names.map((n) => [n, body.ids[n] ?? null])) })))
      .catch(() => {}) // 실패하면 링크 없이 이름만
  }, [missingKey])

  const change = (key, patch) => setItems((prev) => prev.map((it) => (it.key === key ? { ...it, ...patch } : it)))
  // 직접 고친 이름으로 약 데이터를 다시 찾는다 (공공 API까지). 찾는 동안 이름을 또 고치면 늦게 온 결과는 버린다
  async function recheck(key, name) {
    change(key, { check: { name, status: 'loading' } })
    let check
    try {
      check = { name, status: 'done', result: await checkEnvelopeName(name) }
    } catch {
      check = { name, status: 'error' }
    }
    setItems((prev) => prev.map((it) => (it.key === key && it.check?.name === name ? { ...it, check } : it)))
  }

  if (!photo.drugs.length) {
    return (
      <p className="text-sm text-slate-700">
        사진에서 약 이름을 찾지 못했어요. 약 이름이 잘 보이게 다시 찍어 주시거나, 약 이름을 직접 입력해 주세요.
      </p>
    )
  }

  const rowsOf = (list) => (
    <ul className="space-y-1.5">
      {list.map((it) => (
        <Row key={it.key} item={it} drugId={drugIds[viewOf(it).linkName]} canEdit={canEdit} onChange={change} onRecheck={recheck} />
      ))}
    </ul>
  )

  return (
    <div className="space-y-2">
      <p className="text-sm text-slate-700">
        {found.length ? `찾은 약 ${found.length}개예요. 맞는 약만 골라 주세요.` : '약 데이터에서 찾은 약이 없어요.'}
      </p>
      {found.length > 0 && rowsOf(found)}
      <p className="text-xs text-amber-700">{MISSING_NOTE}</p>
      {lookupFailed && <p className="text-xs text-amber-700">{LOOKUP_FAILED_NOTE}</p>}
      {views.some((v) => v.drug.name || v.drug.read_text) && (
        <p className="text-xs text-slate-500">글자를 잘못 읽었을 수 있어요. 봉투와 꼭 비교해 보세요.</p>
      )}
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
      <AddToMine items={views} readDate={photo.dispense_date ?? null} added={photo.added} onAdded={onAdded} />
    </div>
  )
}
