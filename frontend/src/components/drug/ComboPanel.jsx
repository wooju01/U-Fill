import { useEffect } from 'react'
import { Link } from 'react-router-dom'
import { listCurrentMedications } from '../../api'
import { MAX_COMBO_DRUGS } from '../../constants/drugs.js'
import { ROUTES } from '../../constants/routes.js'
import { addCombo, checkCombo, comboKey, keepChecked, removeCombo, setComboChecked, useComboList } from '../../hooks/comboList.js'
import { useApi } from '../../hooks/useApi.js'
import { buttonClass } from '../../styles/classes.js'
import { ErrorMessage } from '../common/Status.jsx'
import DrugNameLink from './DrugNameLink.jsx'
import InteractionWarnings from './InteractionWarnings.jsx'

// 검색 결과 카드의 '＋ 조합확인' 버튼. 식약처 DUR은 사람 약만 있어 동물용 약에는 보이지 않는다
export function ComboAddButton({ drug }) {
  const { added } = useComboList()
  if (drug.kind !== 'human') return null
  const key = comboKey(drug.id)
  const inList = added.some((a) => a.key === key)
  return (
    <button
      type="button"
      aria-pressed={inList}
      title={inList ? '조합확인 목록에서 빼기' : '조합확인 목록에 담기'}
      onClick={() => (inList ? removeCombo(key) : addCombo(drug.id, drug.product_name))}
      className={`whitespace-nowrap rounded-full border px-3 py-1.5 text-xs font-medium transition-colors ${
        inList ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-slate-200 text-slate-600 hover:bg-bubble hover:text-slate-900'
      }`}
    >
      {inList ? '✓ 담음' : '＋ 조합확인'}
    </button>
  )
}

// 같은 약이 여러 번 처방돼 있어도 목록에는 한 줄만
function currentItems(meds) {
  const byKey = new Map()
  for (const m of meds ?? []) {
    const key = comboKey(m.drug_id, m.drug_name)
    if (!byKey.has(key)) byKey.set(key, { key, id: m.drug_id, name: m.drug_name })
  }
  return [...byKey.values()]
}

function Row({ item, checked, full, onRemove }) {
  return (
    <li className="flex items-start gap-2 py-1.5 text-sm">
      <input type="checkbox" className="mt-1" aria-label={`${item.name} 고르기`} checked={checked}
        disabled={full && !checked} title={full && !checked ? `한 번에 ${MAX_COMBO_DRUGS}개까지 고를 수 있어요` : undefined}
        onChange={(e) => setComboChecked([item.key], e.target.checked)} />
      <span className="min-w-0 flex-1 break-words"><DrugNameLink id={item.id}>{item.name}</DrugNameLink></span>
      {onRemove && (
        <button type="button" onClick={onRemove} aria-label={`${item.name} 목록에서 빼기`} title="목록에서 빼기"
          className="px-1 text-slate-400 hover:text-red-600">✕</button>
      )}
    </li>
  )
}

// 결과 맨 위 한 줄. 경고가 없어도 '안전하다'고 말하지 않는다
function headline(data) {
  if (data.contraindications.length) return ['함께 먹으면 안 되는 조합이 있어요', 'bg-red-50 text-red-800']
  if (data.same_ingredients.length || data.duplicates.length) return ['겹치는 약이 있어 주의가 필요해요', 'bg-amber-50 text-amber-900']
  if (data.unchecked.length) return ['일부 약은 확인하지 못했어요', 'bg-slate-100 text-slate-800']
  return ['확인된 경고가 없어요', 'bg-slate-100 text-slate-800']
}

function ComboResult({ result }) {
  const { data, notFound } = result
  const [title, color] = data
    ? headline({ ...data, unchecked: [...data.unchecked, ...notFound] })
    : ['견줄 수 있는 약이 2개가 안 돼 확인하지 못했어요', 'bg-slate-100 text-slate-800']
  return (
    <div className="mt-3 space-y-2" aria-live="polite">
      <p className={`rounded-2xl px-3 py-2.5 text-sm font-semibold ${color}`}>{title}</p>
      {data && <InteractionWarnings result={data} />}
      {notFound.length > 0 && (
        <p className="text-sm text-amber-800">약 정보를 찾지 못해 확인에서 빠진 약: {notFound.join(', ')}</p>
      )}
      {data && <p className="text-sm text-slate-600">{data.explanation}</p>}
    </div>
  )
}

// 약 검색 화면 오른쪽 '조합확인' 목록: 지금 먹는 약(기본) + 검색 결과에서 담은 약 → 골라서 조합 확인
export default function ComboPanel() {
  const { added, checked, loading, error, result } = useComboList()
  const meds = useApi(listCurrentMedications)
  const mine = currentItems(meds.data?.items)
  const mineKeys = new Set(mine.map((m) => m.key))
  // 이미 먹는 약을 또 담았으면 '지금 먹는 약' 줄로만 보여 준다
  const picked = added.filter((a) => !mineKeys.has(a.key))
  const selected = [...mine, ...picked].filter((m) => checked[m.key])
  const allMine = mine.length > 0 && mine.every((m) => checked[m.key])
  const full = selected.length >= MAX_COMBO_DRUGS
  const tooMany = selected.length > MAX_COMBO_DRUGS
  // 다 골랐거나 더 고를 수 없으면 '모두 해제'
  const clearMine = allMine || (full && mine.some((m) => checked[m.key]))

  useEffect(() => {
    if (meds.data) keepChecked([...currentItems(meds.data.items), ...added].map((m) => m.key))
  }, [meds.data, added])

  return (
    <>
    {/* 좁은 화면에서는 목록이 검색 결과 아래에 있어서, 고른 약이 있으면 바로 내려가는 버튼을 띄운다 */}
    {selected.length > 0 && (
      <button type="button" onClick={() => document.getElementById('combo-panel')?.scrollIntoView({ behavior: 'smooth' })}
        className="fixed bottom-4 right-4 z-10 rounded-full bg-emerald-600 px-4 py-2 text-sm font-medium text-white shadow-lg md:hidden">
        조합확인 목록 ({selected.length})
      </button>
    )}
    <aside id="combo-panel" aria-label="조합확인 목록"
      className="mt-6 mb-16 scroll-mt-60 rounded-3xl bg-panel p-5 ring-1 ring-slate-200 md:sticky md:top-28 md:mb-0 md:mt-0 md:max-h-[calc(100dvh-8rem)] md:overflow-y-auto">
      <h2 className="text-[15px] font-semibold text-slate-900">조합확인</h2>
      <p className="mt-1 text-xs text-slate-500">함께 먹어도 되는지 볼 약을 2~{MAX_COMBO_DRUGS}개 고르세요.</p>

      <div className="mt-3 flex items-center justify-between">
        <h3 className="text-xs font-semibold text-slate-500">지금 먹는 약</h3>
        {mine.length > 1 && (
          <button type="button" className="text-xs text-emerald-700 hover:underline disabled:text-slate-400 disabled:no-underline"
            disabled={full && !clearMine} onClick={() => setComboChecked(mine.map((m) => m.key), !clearMine)}>
            {clearMine ? '모두 해제' : '모두 선택'}
          </button>
        )}
      </div>
      {meds.loading && <p className="py-1 text-sm text-slate-500">불러오는 중…</p>}
      <ErrorMessage error={meds.error} />
      {meds.data && mine.length === 0 && (
        <p className="py-1 text-sm text-slate-500">
          오늘 복용 기간인 약이 없어요. <Link to={ROUTES.medications} className="text-emerald-700 hover:underline">내 정보에서 등록</Link>
        </p>
      )}
      <ul>{mine.map((m) => <Row key={m.key} item={m} checked={!!checked[m.key]} full={full} />)}</ul>

      <h3 className="mt-3 text-xs font-semibold text-slate-500">검색에서 담은 약</h3>
      {picked.length === 0 && <p className="py-1 text-sm text-slate-500">검색 결과에서 ‘＋ 조합확인’을 누르면 여기에 담겨요.</p>}
      <ul>{picked.map((m) => <Row key={m.key} item={m} checked={!!checked[m.key]} full={full} onRemove={() => removeCombo(m.key)} />)}</ul>

      <button type="button" className={`${buttonClass} mt-4 w-full rounded-full py-2.5`} disabled={selected.length < 2 || tooMany || loading}
        onClick={() => checkCombo(selected)}>
        {loading ? '확인하는 중…' : `조합 확인 (${selected.length}개 선택)`}
      </button>
      {full && (
        <p className="mt-1 text-xs text-amber-800">한 번에 {MAX_COMBO_DRUGS}개까지 고를 수 있어요. 다른 약을 보려면 고른 약을 먼저 빼 주세요.</p>
      )}
      {loading && <p className="mt-1 text-xs text-slate-500">처음 확인하는 약은 식약처에서 찾느라 1~2분 걸릴 수 있어요.</p>}
      <ErrorMessage error={error} />
      {result && <ComboResult result={result} />}
    </aside>
    </>
  )
}
