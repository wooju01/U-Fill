import { useSyncExternalStore } from 'react'
// '../api'에서 가져오면 api/auth.js와 서로 물려서 파일에서 바로 가져온다
import { resolveHumanDrug } from '../api/drugs.js'
import { checkInteractions } from '../api/interactions.js'
import { MAX_COMBO_DRUGS } from '../constants/drugs.js'

// 약 검색 화면 오른쪽 '조합확인' 목록. 화면 밖에 두어 약 상세 화면에 갔다 와도 남는다.
// - added: 검색 결과에서 담은 약 [{key, id, name}], checked: 고른 약의 key → true
// - 지금 먹는 약은 여기 저장하지 않고 화면을 열 때마다 서버에서 받는다
// - 담은 약·고른 약만 sessionStorage에 남긴다 (탭을 닫거나 로그인·로그아웃하면 지움)
const KEY = 'ufill.combo.v1'
const NO_RESULT = { loading: false, error: null, result: null }
const EMPTY = { added: [], checked: {}, ...NO_RESULT }

function load() {
  try {
    const s = JSON.parse(sessionStorage.getItem(KEY))
    return { ...EMPTY, added: s?.added ?? [], checked: s?.checked ?? {} }
  } catch {
    return EMPTY
  }
}

let state = load()
// 고른 약이 바뀌면 늘어난다. 늦게 온 예전 결과를 버린다
let run = 0
const listeners = new Set()

function set(patch) {
  state = { ...state, ...patch }
  try {
    sessionStorage.setItem(KEY, JSON.stringify({ added: state.added, checked: state.checked }))
  } catch {
    // 저장하지 못해도 화면은 그대로 동작한다
  }
  listeners.forEach((fn) => fn())
}

// 목록·고른 약이 바뀌면 전에 나온 결과는 지금 고른 조합의 것이 아니므로 지운다
function change(patch) {
  run++
  set({ ...NO_RESULT, ...patch })
}

function subscribe(fn) {
  listeners.add(fn)
  return () => listeners.delete(fn)
}

export function useComboList() {
  return useSyncExternalStore(subscribe, () => state)
}

// 약 번호를 알면 번호로, 모르면 이름으로 같은 약인지 본다
export const comboKey = (id, name) => (id != null ? `d${id}` : `n${name}`)

// 고른 약에 keys를 앞에서부터 더한다. 한 번에 고를 수 있는 수를 넘으면 나머지는 고르지 않는다
function withChecked(keys) {
  const checked = { ...state.checked }
  for (const key of keys) {
    if (Object.keys(checked).length >= MAX_COMBO_DRUGS) break
    checked[key] = true
  }
  return checked
}

// 검색 결과에서 담기. 담은 약은 바로 확인하려는 약이라 고른 채로 넣는다 (이미 다 골랐으면 담기만)
export function addCombo(id, name) {
  const key = comboKey(id, name)
  const added = state.added.some((a) => a.key === key) ? state.added : [...state.added, { key, id, name }]
  change({ added, checked: withChecked([key]) })
}

export function removeCombo(key) {
  const { [key]: _dropped, ...checked } = state.checked
  change({ added: state.added.filter((a) => a.key !== key), checked })
}

export function setComboChecked(keys, on) {
  if (on) return change({ checked: withChecked(keys) })
  const checked = { ...state.checked }
  keys.forEach((key) => delete checked[key])
  change({ checked })
}

// 목록에서 사라진 약(복용이 끝난 내 약 등)이 고른 수에 들어가지 않게 지운다
export function keepChecked(keys) {
  const gone = Object.keys(state.checked).filter((key) => !keys.includes(key))
  if (gone.length) setComboChecked(gone, false)
}

// 고른 약들의 조합 확인. 약 번호가 없는 내 약(심평원 가져오기·직접 입력)은 이름으로 약 번호를 먼저 찾는다
export async function checkCombo(items) {
  const mine = ++run
  set({ loading: true, error: null, result: null })
  try {
    const ids = await Promise.all(
      items.map((m) => (m.id != null ? m.id : resolveHumanDrug(m.name).then((r) => r.id ?? null, () => null))),
    )
    const notFound = items.filter((_, i) => ids[i] == null).map((m) => m.name)
    const known = [...new Set(ids.filter((id) => id != null))]
    // 판정은 서버 규칙이 한다. 두 개가 안 되면 견줄 짝이 없어 부르지 않는다
    const data = known.length >= 2 ? await checkInteractions(known.slice(0, MAX_COMBO_DRUGS), false) : null
    if (mine === run) set({ loading: false, result: { data, notFound } })
  } catch (error) {
    if (mine === run) set({ loading: false, error })
  }
}

export function clearComboList() {
  run++
  set({ ...EMPTY })
}
