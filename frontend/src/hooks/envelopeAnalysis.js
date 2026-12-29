import { useSyncExternalStore } from 'react'
import { analyzeEnvelopeStream, checkEnvelopeName } from '../api/ocr.js'

// 약 봉투 분석 상태를 화면(컴포넌트) 밖에 둔다 (사용자 요청).
// - 분석 중에 다른 화면에 갔다 와도 분석은 계속되고, 돌아오면 진행 상황·결과가 그대로 보인다
// - 끝난 결과·고른 이름·고친 칸·고른 조제일자는 sessionStorage에 남겨 새로고침해도 보인다. 탭을 닫으면 지워진다 (사용자 결정 B)
// - 새로고침하면 진행 중이던 분석 요청은 끊긴다. 그때는 '분석이 멈췄어요' 안내를 보여 준다
// - 로그인·로그아웃하면 지운다 (같은 탭에서 다른 사람이 보지 않게)
const KEY = 'ufill.envelope.v1'

const EMPTY = {
  data: null, // 분석 결과
  error: null, // 분석 오류 (ApiError, 저장하지 않음)
  loading: false,
  progress: { step: 'prepare', lines: 0, readSince: null }, // readSince: 글자 읽기를 시작한 시각 (지난 초 표시용)
  chosen: {}, // 줄 번호 → '혹시 이 약인가요?'에서 고른 이름
  edits: {}, // 줄 번호 → '수정'으로 고친 칸 {name?, amount, unit, times_per_day, days, timing}
  // 줄 번호 → 직접 고친 이름으로 약 데이터를 다시 찾은 결과 {name, status: 'loading'|'done'|'error', result}
  checks: {},
  dispenseDate: null, // 직접 고른 조제일자 'YYYYMMDD' (없으면 봉투에서 읽은 날짜, 그것도 없으면 오늘)
  interrupted: false, // 분석 중에 새로고침해서 멈춤
  // 분석한 사진의 브라우저 안 주소(blob:). 탭 메모리에만 두고 sessionStorage에는 넣지 않아 새로고침하면 사라진다 (사용자 결정 A)
  photoUrl: null,
}

// 사진 주소를 바꾸거나 지울 때 전 주소를 풀어 메모리를 돌려준다
function releasePhoto() {
  if (state.photoUrl) URL.revokeObjectURL(state.photoUrl)
}

function load() {
  try {
    const s = JSON.parse(sessionStorage.getItem(KEY))
    if (!s) return EMPTY
    if (s.loading) return { ...EMPTY, interrupted: true }
    // 찾는 중에 새로고침하면 요청이 끊기므로 끝난 결과만 되살리고, 나머지는 '다시 찾기'로 보여 준다
    const checks = Object.fromEntries(
      Object.entries(s.checks ?? {}).map(([i, c]) => [i, c.status === 'done' ? c : { ...c, status: 'error' }]),
    )
    return { ...EMPTY, data: s.data ?? null, chosen: s.chosen ?? {}, edits: s.edits ?? {}, checks, dispenseDate: s.dispenseDate ?? null }
  } catch {
    return EMPTY
  }
}

let state = load()
// 분석을 새로 시작하거나 지우면 늘어난다. 끝난 분석의 번호가 다르면 결과를 버린다
let run = 0
// 진행 중인 분석 요청을 끊을 때 쓴다 ('분석 취소')
let controller = null
// 고른 사진 파일. 다른 화면에 갔다 와도 '분석 시작하기'를 누를 수 있게 화면 밖에 둔다 (사진 주소와 같이 탭 메모리에만, 새로고침하면 사라짐)
let pickedFile = null
export const pickedPhoto = () => pickedFile
const listeners = new Set()

function persist() {
  try {
    if (state.loading) sessionStorage.setItem(KEY, JSON.stringify({ loading: true }))
    else if (state.data) sessionStorage.setItem(KEY, JSON.stringify({ data: state.data, chosen: state.chosen, edits: state.edits, checks: state.checks, dispenseDate: state.dispenseDate }))
    else sessionStorage.removeItem(KEY)
  } catch {
    // 저장 공간이 꽉 차는 등 실패해도 화면은 그대로 동작한다 (새로고침하면 사라질 뿐)
  }
}

function set(patch) {
  state = { ...state, ...patch }
  persist()
  listeners.forEach((fn) => fn())
}

function subscribe(fn) {
  listeners.add(fn)
  return () => listeners.delete(fn)
}

export function useEnvelopeAnalysis() {
  return useSyncExternalStore(subscribe, () => state)
}

export async function startAnalysis(file) {
  const mine = ++run
  controller?.abort()
  controller = new AbortController()
  const { signal } = controller
  // 사진을 고를 때 이미 만든 주소가 있으면 그대로 쓴다 (고른 직후부터 오른쪽에 보여 줌)
  const photoUrl = state.photoUrl ?? URL.createObjectURL(file)
  set({ ...EMPTY, loading: true, photoUrl })
  const onProgress = (event) => {
    if (mine !== run) return
    const p = state.progress
    if (event.type === 'lines') set({ progress: { ...p, lines: event.count } })
    else set({ progress: { ...p, step: event.step, readSince: event.step === 'read' ? Date.now() : p.readSince } })
  }
  try {
    const data = await analyzeEnvelopeStream(file, onProgress, signal)
    if (mine === run) set({ data, loading: false })
  } catch (error) {
    if (mine === run) set({ error, loading: false })
  }
}

// 사진을 고르면 분석 전이라도 바로 오른쪽에 보여 준다 (사용자 요청). 새 사진을 고르면 전 사진의 결과는 지운다
export function selectPhoto(file) {
  run++
  controller?.abort()
  controller = null
  releasePhoto()
  pickedFile = file || null
  set({ ...EMPTY, photoUrl: file ? URL.createObjectURL(file) : null })
}

export const chooseName = (index, name) => set({ chosen: { ...state.chosen, [index]: name } })

export const editDrug = (index, values) => set({ edits: { ...state.edits, [index]: values } })

// 직접 고친 이름으로 약 데이터를 다시 찾는다 (사용자 결정: 사진 분석과 같은 기준, 공공 API까지).
// 이름이 바뀌면 전에 고른 '혹시 이 약인가요?' 이름은 지운다. 찾는 동안 이름을 또 고치면 늦게 온 결과는 버린다
export async function recheckName(index, name) {
  const mine = run
  const { [index]: _dropped, ...chosen } = state.chosen
  set({ chosen, checks: { ...state.checks, [index]: { name, status: 'loading' } } })
  const current = () => mine === run && state.checks[index]?.name === name
  try {
    const result = await checkEnvelopeName(name)
    if (current()) set({ checks: { ...state.checks, [index]: { name, status: 'done', result } } })
  } catch {
    if (current()) set({ checks: { ...state.checks, [index]: { name, status: 'error' } } })
  }
}

// 이름을 원래대로 되돌리면 다시 찾은 결과도 지운다
export function clearNameCheck(index) {
  if (!(index in state.checks)) return
  const { [index]: _dropped, ...checks } = state.checks
  set({ checks })
}

export const setDispenseDate = (date) => set({ dispenseDate: date })

// '분석 취소'와 로그인·로그아웃 때 부른다. 진행 중인 분석 요청을 끊고, 사진을 넣기 전 상태로 되돌린다 (사용자 요청)
export function clearEnvelopeAnalysis() {
  run++
  controller?.abort()
  controller = null
  releasePhoto()
  pickedFile = null
  set({ ...EMPTY })
}
