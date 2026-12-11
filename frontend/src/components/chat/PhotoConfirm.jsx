import { useState } from 'react'
import { MAX_DRUG_NAMES } from '../../constants/drugs'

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
  }
}

function Row({ item, disabled, onChange }) {
  const set = (patch) => onChange({ ...item, ...patch })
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
            onBlur={() => set({ editing: false, checked: !!item.name.trim() })}
            onKeyDown={(e) => e.key === 'Enter' && !e.nativeEvent.isComposing && e.currentTarget.blur()}
            className="min-w-0 flex-1 rounded-md border border-slate-300 bg-white px-2 py-0.5 text-sm outline-none focus:border-emerald-400"
          />
        ) : (
          <span className="min-w-0 flex-1 truncate text-sm font-medium text-slate-800">
            {item.name || <span className="text-slate-400">글자가 흐려서 읽을 수 없어요</span>}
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
      {!item.confirmed && (
        <p className="mt-1 pl-6 text-xs text-amber-800">
          {item.unclear
            ? <>사진에서 읽힌 글자: &lsquo;{item.text}&rsquo; (?는 흐린 글자). 사진과 비교해 이름을 고치거나 아래에서 골라 주세요.</>
            : <>사진에서 &lsquo;{item.text}&rsquo;(으)로 읽었는데 같은 이름의 약을 찾지 못했어요. 이름이 맞는지 확인해 주세요.</>}
          {!disabled && item.suggestions.map((s) => (
            <button
              key={s}
              type="button"
              onClick={() => set({ name: s, checked: true })}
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

export default function PhotoConfirm({ photo, onAsk }) {
  const [items, setItems] = useState(() => photo.drugs.map(toItem))
  const disabled = photo.used || !onAsk
  const picked = items.filter((it) => it.checked && it.name.trim()).map((it) => it.name.trim())
  const tooMany = picked.length > MAX_DRUG_NAMES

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
          <Row key={it.key} item={it} disabled={disabled} onChange={(next) => setItems((prev) => prev.map((p) => (p.key === next.key ? next : p)))} />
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
    </div>
  )
}
