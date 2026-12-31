import { useSyncExternalStore } from 'react'
import { findPillCandidates, readPillImprint, readPillLook } from '../api'
import { cropShape, shrinkImage } from '../utils/image.js'

// 서버가 받는 사진 크기 (routers/_image.py). 줄여도 이보다 크면 원래 사진은 보내지 않는다 (자른 알약이 대신 저장됨)
const MAX_PHOTO_BYTES = 10 * 1024 * 1024
// 저장용 원래 사진: 긴 쪽 1600px JPEG로 줄인다 (서버가 다시 줄여 저장, 원본은 저장하지 않음)
const savable = async (file) => {
  if (!file) return null
  const small = await shrinkImage(file, 1600, 0.85)
  return small.size <= MAX_PHOTO_BYTES ? small : null
}

// 알약 사진 분석 상태를 화면(컴포넌트) 밖에 둔다 — 약 봉투(hooks/envelopeAnalysis.js)와 같은 방식 (사용자 요청)
// - 분석 중에 다른 화면에 갔다 와도 분석(겉모습 → 각인 → 약 찾기)은 계속되고, 돌아오면 진행 상황·결과가 그대로 보인다
// - 모두 탭 메모리에만 둔다. 새로고침하면 사진·고른 모양·결과가 함께 사라지고 처음 화면이 된다 (사용자 결정 2026-12-31)
// - 로그인·로그아웃·탈퇴하면 지운다 (같은 탭에서 다른 사람이 보지 않게)
// 예전 버전이 탭 저장소에 남긴 분석 결과를 지운다 (지금은 저장하지 않음)
try {
  sessionStorage.removeItem('ufill.pill.v1')
} catch {
  // 저장소를 못 쓰는 브라우저면 지울 것도 없다
}

const NO_SIDE = { file: null, box: null }

const EMPTY_RESULT = {
  step: null, // 'prepare' | 'look' | 'imprint' | 'search' | null
  stepSince: null, // 지금 단계를 시작한 시각 (화면을 옮겨 와도 지난 초가 이어지게)
  look: null,
  lookError: null, // 오류(ApiError)는 저장하지 않는다
  imprint: null, // 화면의 각인 칸 { front, back }
  imprintError: null,
  read: null, // AI가 읽은 각인 (고쳤는지 견줄 때)
  found: null, // 약 찾기 결과
  error: null,
}

const EMPTY = {
  ...EMPTY_RESULT,
  // 면마다 { file, box } — box는 고른 알약 모양 (꼭 골라야 분석함). 탭 메모리에만
  front: NO_SIDE,
  back: NO_SIDE,
  // 뒷면 사진도 함께 분석했는지
  hadBack: false,
}

let state = EMPTY
// 분석을 새로 시작하거나 지우면 늘어난다. 끝난 단계의 번호가 다르면 결과를 버린다
let run = 0
// 진행 중인 요청을 끊을 때 쓴다 ('분석 취소')
let controller = null
const listeners = new Set()

function set(patch) {
  state = { ...state, ...patch }
  listeners.forEach((fn) => fn())
}

function subscribe(fn) {
  listeners.add(fn)
  return () => listeners.delete(fn)
}

export function usePillAnalysis() {
  return useSyncExternalStore(subscribe, () => state)
}

// 진행 중인 요청을 끊고 앞 결과를 지운다 (사진·고른 모양을 바꾸면 다른 사진의 결과가 남지 않게)
function resetResult() {
  run++
  controller?.abort()
  controller = null
  return { ...EMPTY_RESULT, hadBack: Boolean(state.back.file) }
}

// 새 사진이면 고른 모양도 지운다
export function setPillPhoto(which, file) {
  const result = resetResult()
  set({ ...result, [which]: { file, box: null }, hadBack: which === 'back' ? Boolean(file) : result.hadBack })
}

export function setPillBox(which, box) {
  set({ ...resetResult(), [which]: { ...state[which], box } })
}

export const setImprint = (imprint) => set({ imprint })

const withImprint = (l, text) => ({ shape: '', color: '', line: '', form: '', ...l, imprint: text ?? '' })

// ③ 약 찾기 (AI 없음). 겉모습을 못 읽었으면 각인만으로. 각인을 고쳐 다시 찾을 때도 이것만 부른다
export async function searchPill(mine = ++run) {
  if (mine !== run) return
  const { look, imprint, hadBack } = state
  set({ step: 'search', stepSince: Date.now(), error: null })
  try {
    const found = await findPillCandidates(withImprint(look?.front, imprint?.front), hadBack ? withImprint(look?.back, imprint?.back) : null)
    if (mine === run) set({ step: null, found })
  } catch (error) {
    if (mine === run) set({ step: null, error })
  }
}

// ① 겉모습 → ② 각인 → ③ 약 찾기를 차례로. 화면을 떠나도 끝까지 이어진다
export async function startPillAnalysis() {
  const mine = ++run
  controller?.abort()
  controller = new AbortController()
  const { signal } = controller
  const { front, back } = state
  const hasBack = Boolean(back.file)
  set({ ...EMPTY_RESULT, step: 'prepare', stepSince: Date.now(), hadBack: hasBack })
  const fail = (error) => mine === run && set({ ...EMPTY_RESULT, error, hadBack: hasBack })
  let f, b, fullFront, fullBack
  try {
    ;[f, b, fullFront, fullBack] = await Promise.all([
      cropShape(front.file, front.box),
      hasBack ? cropShape(back.file, back.box) : null,
      savable(front.file),
      hasBack ? savable(back.file) : null,
    ])
  } catch (error) {
    return fail(error)
  }
  if (mine !== run) return
  set({ step: 'look', stepSince: Date.now() })
  // ① 겉모습 — 실패해도 각인은 읽어 본다. 너무 어두운 사진이면 각인도 못 읽으니 멈춘다
  let look = null
  try {
    look = await readPillLook(f.file, b?.file, signal, { front: fullFront, back: fullBack })
    if (mine !== run) return
    set({ look, step: 'imprint', stepSince: Date.now() })
  } catch (error) {
    if (mine !== run) return
    if (error.code === 'PHOTO_TOO_DARK') return fail(error)
    set({ lookError: error, step: 'imprint', stepSince: Date.now() })
  }
  // ② 각인 — 실패하면 빈칸으로 두고 직접 넣게 한다
  let imprint = { front: '', back: '' }
  try {
    const res = await readPillImprint(f.file, b?.file, { front: f.turned, back: b?.turned }, signal)
    imprint = { front: res.front ?? '', back: res.back ?? '' }
  } catch (error) {
    if (mine !== run) return
    set({ imprintError: error })
  }
  if (mine !== run) return
  if (!look && !imprint.front && !imprint.back) {
    // 둘 다 못 읽었으면 찾을 기준이 없다 — 각인을 직접 넣으면 찾을 수 있다
    return set({ imprint, read: imprint, step: null })
  }
  set({ imprint, read: imprint })
  await searchPill(mine)
}

// '분석 취소'와 로그인·로그아웃·탈퇴 때 부른다. 진행 중인 요청을 끊고, 사진을 넣기 전 상태로 되돌린다
export function clearPillAnalysis() {
  run++
  controller?.abort()
  controller = null
  set({ ...EMPTY })
}
