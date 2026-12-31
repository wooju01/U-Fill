import { useEffect, useId, useRef, useState } from 'react'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import {
  clearPillAnalysis,
  searchPill,
  setImprint,
  setPillBox,
  setPillPhoto,
  startPillAnalysis,
  usePillAnalysis,
} from '../hooks/pillAnalysis.js'
import StepProgress from '../components/common/StepProgress.jsx'
import Icon from '../components/common/Icon.jsx'
import { buttonClass } from '../styles/classes.js'
import { toJpegIfHeic } from '../utils/image.js'

// 알약 사진으로 약 찾기 (사용자 결정 2026-12-22): 앞면(필수)·뒷면(선택) 사진에서 알약 한 알을 모양(원형·타원형·캡슐형)으로 감싸면(필수)
// ① Qwen3.5-4B가 모양·색을 읽어 먼저 보여 주고 → ② 같은 모델에 각인을 따로 묻고 → ③ 식약처 낱알식별 정보에서 후보를 찾는다.
// 각인은 사용자가 확인·고칠 수 있고, 고치면 ③만 다시 부른다 (AI를 다시 부르지 않음). 분석하면 원래 사진을 보기용으로 줄여 내 계정에 저장한다 (건강정보 동의 필요, 2026-12-29).
// 상태는 화면 밖(hooks/pillAnalysis)에 둔다 — 약 봉투처럼 다른 화면에 갔다 와도 분석이 이어지고 결과가 남는다 (사용자 요청 2026-12-28)

const FIELDS = [
  ['shape', '모양'],
  ['color', '색'],
  ['line', '분할선'],
  ['form', '제형'],
]

// 분할선 값(식약처 표기) → 화면 글
const LINE_LABELS = { '-': '한 줄', '+': '십자' }

// 고른 사진을 미리 보여 줄 브라우저 안 주소 (사진을 바꾸거나 화면을 떠나면 푼다)
function usePreview(file) {
  const [url, setUrl] = useState(null)
  useEffect(() => {
    if (!file) return setUrl(null)
    const u = URL.createObjectURL(file)
    setUrl(u)
    return () => URL.revokeObjectURL(u)
  }, [file])
  return url
}

// 알약 모양 고르기 (사용자 결정 2026-12-22): 네모 대신 원형·타원형·캡슐형 중 하나를 알약에 맞춰 놓고 돌린다.
// 고른 모양 바깥은 지워서 보낸다(utils/image.cropShape) — 네모면 귀퉁이의 포장·은박 글자를 각인으로 읽음(실측 '250').
// box는 사진 원본 픽셀 기준 { cx, cy, rx, ry, angle(라디안), kind } — rx는 모양 자체의 가로(돌리기 전) 반지름
const KINDS = [
  ['round', '원형'],
  ['oval', '타원형'],
  ['capsule', '캡슐형'],
]
// 너무 작게 그린 모양은 고르지 않은 것으로 본다 (사진 짧은 쪽에 대한 반지름 비율)
const MIN_R = 0.015
// 돌리기 손잡이가 모양에서 떨어진 거리 (화면 px)
const ROTATE_GAP = 28
const clamp = (v, lo = 0, hi = 1) => Math.min(hi, Math.max(lo, v))

// 사진 좌표 ↔ 모양 안 좌표 (모양 가운데가 0, 모양 기울기만큼 돌린 축)
function toLocal(s, p) {
  const dx = p.x - s.cx
  const dy = p.y - s.cy
  const c = Math.cos(s.angle)
  const n = Math.sin(s.angle)
  return { x: dx * c + dy * n, y: -dx * n + dy * c }
}
function toWorld(s, x, y) {
  const c = Math.cos(s.angle)
  const n = Math.sin(s.angle)
  return { x: s.cx + x * c - y * n, y: s.cy + x * n + y * c }
}
function insideShape(s, p) {
  const l = toLocal(s, p)
  if (s.kind === 'capsule') return Math.abs(l.x) <= s.rx * 1.1 && Math.abs(l.y) <= s.ry * 1.1
  return (l.x / s.rx) ** 2 + (l.y / s.ry) ** 2 <= 1.2
}
// 모양 종류를 바꾸면: 원형은 지름을 맞추고, 원형에서 바꾸면 세로를 줄여 바뀐 게 보이게 한다
function fitKind(s, kind) {
  if (kind === 'round') {
    const r = Math.max(s.rx, s.ry)
    return { ...s, kind, rx: r, ry: r }
  }
  if (s.kind === 'round') return { ...s, kind, ry: s.rx * 0.6 }
  return { ...s, kind }
}

// ▲(글자 위쪽)만 90도 옮긴다: 축을 돌리고 가로·세로 반지름을 맞바꿔 테두리는 그대로 — 글자가 알약의 긴 방향과 직각이거나 거꾸로일 때
function turnUpMark(s) {
  return { ...s, rx: s.ry, ry: s.rx, angle: s.angle + Math.PI / 2 }
}

// 모양 그림 (사진 원본 좌표의 SVG 안)
function ShapeSvg({ s, ...props }) {
  const deg = (s.angle * 180) / Math.PI
  const r = Math.min(s.rx, s.ry)
  return (
    <g transform={`translate(${s.cx} ${s.cy}) rotate(${deg})`}>
      {s.kind === 'capsule' ? (
        <rect x={-s.rx} y={-s.ry} width={s.rx * 2} height={s.ry * 2} rx={r} ry={r} {...props} />
      ) : (
        <ellipse rx={s.rx} ry={s.ry} {...props} />
      )}
    </g>
  )
}

// '글자 위쪽' 표시 (▲, 세 모양 모두) — 각인 글자의 위쪽을 가리키게 돌려 맞추면 그만큼 세워 보낸다
function UpMark({ s }) {
  const deg = (s.angle * 180) / Math.PI
  const r = Math.sqrt(s.rx * s.ry) // 원형이면 반지름 그대로, 길쭉하면 그 사이 크기
  // 정삼각형에 가까우면 60도 돌렸을 때 ▼로 보여서 뾰족한 화살촉으로 그린다
  const top = -s.ry * 0.95
  return (
    <g transform={`translate(${s.cx} ${s.cy}) rotate(${deg})`}>
      <polygon points={`0,${top} ${-r * 0.12},${top + r * 0.38} 0,${top + r * 0.3} ${r * 0.12},${top + r * 0.38}`} fill="#34d399" stroke="white" strokeWidth="1" vectorEffect="non-scaling-stroke" />
    </g>
  )
}

// 사진을 고르고, 알약 모양을 골라 사진 위에서 끌어 알약 한 알을 감싼다.
// 모양 안을 끌면 옮기고, 초록 점을 끌면 가로·세로 크기를, ↻를 끌면 기울기를 바꾸고, 모양 밖을 끌면 새로 그린다.
// 고른 부분만 원본 해상도로 잘라 보낸다 — 사진 전체를 보내면 서버가 1024px로 줄여 각인이 작아짐 (실측)
// card: 알약·약봉투 검색 화면의 카드 모양 (제목 + 필수/선택 표, 끌어다 놓기 칸, 휴대폰은 '직접 촬영하기'). 채팅 창은 예전 모양 그대로
const isImage = (f) => f && (f.type.startsWith('image/') || /\.(heic|heif)$/i.test(f.name))

// compact: 채팅 알약 창 — 사진을 고르기 전에는 빈 칸을 그리지 않고(창 위의 '사진 업로드' 버튼이 openRef로 고르는 창을 연다), 고른 뒤에만 사진·모양 고르기를 보여 준다
function PhotoPicker({ label, file, box, onChange, onBox, disabled, card = null, compact = false, openRef = null }) {
  const input = useRef(null)
  if (openRef) openRef.current = () => input.current?.click()
  const camera = useRef(null)
  const [over, setOver] = useState(false)
  const frame = useRef(null)
  const img = useRef(null)
  const drag = useRef(null)
  const [draft, setDraft] = useState(null)
  const [kind, setKind] = useState('oval')
  // 사진 원본 크기와 화면 배율(화면 px / 원본 px)
  const [size, setSize] = useState(null)
  const [scale, setScale] = useState(1)
  const maskId = `pill-mask-${useId().replace(/:/g, '')}`
  // 아이폰 사진(HEIC)을 JPG로 바꾸는 중·실패 안내
  const [prep, setPrep] = useState({ busy: false, error: null })
  const url = usePreview(file)

  useEffect(() => {
    const el = img.current
    if (!el) return
    const update = () => el.naturalWidth && setScale(el.getBoundingClientRect().width / el.naturalWidth)
    const ro = new ResizeObserver(update)
    ro.observe(el)
    return () => ro.disconnect()
  }, [url])

  async function pick(f) {
    setSize(null)
    if (!f) return onChange(null)
    setPrep({ busy: true, error: null })
    try {
      onChange(await toJpegIfHeic(f))
      setPrep({ busy: false, error: null })
    } catch {
      setPrep({ busy: false, error: '사진을 열지 못했어요. JPG나 PNG 사진으로 다시 골라 주세요.' })
    }
  }

  // 화면 좌표 → 사진 원본 좌표 (사진 밖으로 끌어도 사진 끝까지만)
  function point(e) {
    const r = frame.current.getBoundingClientRect()
    return { x: clamp((e.clientX - r.left) / r.width) * size.w, y: clamp((e.clientY - r.top) / r.height) * size.h }
  }
  const minR = () => MIN_R * Math.min(size.w, size.h)

  // 돌리기 손잡이 자리: 모양 위쪽, 사진 밖으로 나가면 아래쪽 (side -1 위, +1 아래)
  function rotateHandle(s) {
    const gap = s.ry + ROTATE_GAP / scale
    const top = toWorld(s, 0, -gap)
    const ok = top.x >= 0 && top.y >= 0 && top.x <= size.w && top.y <= size.h
    return ok ? { ...top, side: -1 } : { ...toWorld(s, 0, gap), side: 1 }
  }

  function down(e) {
    if (disabled || !size) return
    e.preventDefault()
    frame.current.setPointerCapture(e.pointerId)
    const p = point(e)
    const handle = e.target.dataset?.handle
    if (handle && box) drag.current = { mode: handle, start: box, side: rotateHandle(box).side }
    else if (box && insideShape(box, p)) drag.current = { mode: 'move', from: p, start: box }
    else drag.current = { mode: 'new', from: p }
    setDraft(box)
  }
  function next(e) {
    const d = drag.current
    const p = point(e)
    const s = d.start
    if (d.mode === 'move') {
      return { ...s, cx: clamp(s.cx + p.x - d.from.x, 0, size.w), cy: clamp(s.cy + p.y - d.from.y, 0, size.h) }
    }
    if (d.mode === 'rotate') {
      return { ...s, angle: Math.atan2(p.y - s.cy, p.x - s.cx) - (d.side * Math.PI) / 2 }
    }
    if (d.mode === 'x' || d.mode === 'y') {
      const l = toLocal(s, p)
      const r = Math.max(minR(), Math.abs(d.mode === 'x' ? l.x : l.y))
      if (s.kind === 'round') return { ...s, rx: r, ry: r }
      return d.mode === 'x' ? { ...s, rx: r } : { ...s, ry: r }
    }
    // 새로 그리기: 누른 곳과 뗀 곳을 맞모서리로 하는 모양
    const rx = Math.abs(p.x - d.from.x) / 2
    const ry = Math.abs(p.y - d.from.y) / 2
    const r = Math.max(rx, ry)
    return {
      cx: (p.x + d.from.x) / 2,
      cy: (p.y + d.from.y) / 2,
      rx: kind === 'round' ? r : rx,
      ry: kind === 'round' ? r : ry,
      angle: 0,
      kind,
    }
  }
  function move(e) {
    if (drag.current) setDraft(next(e))
  }
  function up(e) {
    if (!drag.current) return
    const s = next(e)
    const isNew = drag.current.mode === 'new'
    drag.current = null
    setDraft(null)
    // 그냥 누르기만 했거나 너무 작으면 앞에 고른 모양을 그대로 둔다
    if (!isNew || (s.rx >= minR() && s.ry >= minR())) onBox(s)
  }
  function chooseKind(k) {
    setKind(k)
    if (box) onBox(fitKind(box, k))
  }

  const shown = draft ?? box
  const pct = (v, all) => `${(v / all) * 100}%`
  const handles =
    shown && size && !disabled
      ? [
          { key: 'x', ...toWorld(shown, shown.rx, 0), cls: 'bg-emerald-500 cursor-ew-resize' },
          ...(shown.kind === 'round' ? [] : [{ key: 'y', ...toWorld(shown, 0, shown.ry), cls: 'bg-emerald-500 cursor-ns-resize' }]),
          // ↻로 모양의 기울기와 '글자 위쪽'(▲)을 함께 맞춘다
          { key: 'rotate', ...rotateHandle(shown), cls: 'bg-sky-500 cursor-grab', text: '↻' },
        ]
      : []
  const onFile = (e) => {
    const f = e.target.files[0] ?? null
    e.target.value = ''
    pick(f)
  }
  // 채팅 알약 창: 사진을 고르기 전에는 고르는 창을 열 칸과 준비 안내만 둔다
  if (compact && !url) {
    return (
      <>
        <input ref={input} type="file" accept="image/*" className="hidden" onChange={onFile} />
        {prep.busy && <p className="text-xs text-slate-500">사진 준비 중… (아이폰 사진을 JPG로 바꾸고 있어요)</p>}
        {prep.error && <p className="text-xs text-red-600">{prep.error}</p>}
      </>
    )
  }
  return (
    <div
      className={
        card
          ? 'min-w-0 flex-1 space-y-3 rounded-2xl border border-slate-200 bg-panel p-5 shadow-sm'
          : 'flex-1 space-y-2 rounded-lg border border-slate-200 bg-white p-3'
      }
    >
      {card ? (
        <p className="flex items-center gap-2 text-base font-semibold text-slate-900">
          {card.title}
          <span
            className={`rounded-full px-2 py-0.5 text-xs font-medium ${
              card.required ? 'bg-emerald-600 text-white' : 'bg-slate-100 text-slate-500'
            }`}
          >
            {card.required ? '필수' : '선택'}
          </span>
        </p>
      ) : (
        <p className="text-sm font-medium text-slate-700">{label}</p>
      )}
      <input ref={input} type="file" accept="image/*" className="hidden" onChange={onFile} />
      {/* 휴대폰에서 바로 카메라를 연다 (컴퓨터에서는 파일 고르기와 같아서 버튼은 휴대폰 화면에만) */}
      {card && <input ref={camera} type="file" accept="image/*" capture="environment" className="hidden" onChange={onFile} />}
      {prep.busy && <p className="text-xs text-slate-500">사진 준비 중… (아이폰 사진을 JPG로 바꾸고 있어요)</p>}
      {prep.error && <p className="text-xs text-red-600">{prep.error}</p>}
      {url ? (
        <>
          {!disabled && (
            <div className="flex gap-1" role="group" aria-label="알약 모양">
              {KINDS.map(([k, name]) => (
                <button
                  key={k}
                  type="button"
                  onClick={() => chooseKind(k)}
                  aria-pressed={(box?.kind ?? kind) === k}
                  className={`rounded border px-2 py-1 text-xs ${
                    (box?.kind ?? kind) === k ? 'border-emerald-500 bg-emerald-50 text-emerald-800' : 'border-slate-300 text-slate-600'
                  }`}
                >
                  {name}
                </button>
              ))}
            </div>
          )}
          <div className="flex justify-center rounded border border-slate-200 bg-slate-50 p-1">
            <div
              ref={frame}
              onPointerDown={down}
              onPointerMove={move}
              onPointerUp={up}
              onPointerCancel={() => {
                drag.current = null
                setDraft(null)
              }}
              className={`relative inline-block touch-none select-none ${disabled ? '' : 'cursor-crosshair'}`}
            >
              <img
                ref={img}
                src={url}
                alt={label}
                draggable={false}
                onLoad={(e) => {
                  const el = e.currentTarget
                  setSize({ w: el.naturalWidth, h: el.naturalHeight })
                  setScale(el.getBoundingClientRect().width / el.naturalWidth)
                }}
                className="block max-h-80 max-w-full"
              />
              {shown && size && (
                <svg
                  className="pointer-events-none absolute inset-0 h-full w-full"
                  viewBox={`0 0 ${size.w} ${size.h}`}
                  preserveAspectRatio="none"
                >
                  <defs>
                    <mask id={maskId}>
                      <rect width={size.w} height={size.h} fill="white" />
                      <ShapeSvg s={shown} fill="black" />
                    </mask>
                  </defs>
                  <rect width={size.w} height={size.h} fill="rgba(15,23,42,0.55)" mask={`url(#${maskId})`} />
                  <ShapeSvg s={shown} fill="none" stroke="#34d399" strokeWidth="2" vectorEffect="non-scaling-stroke" />
                  <UpMark s={shown} />
                </svg>
              )}
              {handles.map((h) => (
                <span
                  key={h.key}
                  data-handle={h.key}
                  className={`absolute flex h-5 w-5 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full border-2 border-white text-[11px] leading-none text-white ${h.cls}`}
                  style={{ left: pct(h.x, size.w), top: pct(h.y, size.h) }}
                >
                  {h.text}
                </span>
              ))}
            </div>
          </div>
          <p className={`text-xs ${box ? 'text-emerald-700' : 'text-amber-700'}`}>
            {box
              ? `✔ 고른 모양 안쪽만 보내요 (바깥은 지워요). 안을 끌면 옮기고, 초록 점으로 크기를${
                  box.kind === 'round' ? '' : ', ↻로 기울기를'
                } 맞춰요. 각인 글자가 기울어졌거나 거꾸로면 ↻나 '▲ 90° 돌리기'로 ▲가 글자의 위쪽을 가리키게 해 주세요.`
              : '알약 모양(원형·타원형·캡슐형)을 고르고, 사진 위에서 끌어 알약 한 알을 감싸 주세요. 그다음 알약 테두리에 딱 맞게 크기와 기울기를 맞춰 주세요.'}
          </p>
          {!disabled && (
            <div className="flex gap-3 text-xs text-slate-500">
              {box && (
                <button type="button" onClick={() => onBox(turnUpMark(box))} className="underline">
                  ▲ 90° 돌리기
                </button>
              )}
              {box && (
                <button type="button" onClick={() => onBox(null)} className="underline">
                  고른 부분 지우기
                </button>
              )}
              <button type="button" onClick={() => input.current?.click()} className="underline">
                다른 사진
              </button>
              <button type="button" onClick={() => onChange(null)} className="underline">
                지우기
              </button>
            </div>
          )}
        </>
      ) : card ? (
        <>
          <div
            role="button"
            tabIndex={disabled ? -1 : 0}
            onClick={() => !disabled && input.current?.click()}
            onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && !disabled && input.current?.click()}
            onDragOver={(e) => {
              e.preventDefault()
              if (!disabled) setOver(true)
            }}
            onDragLeave={() => setOver(false)}
            onDrop={(e) => {
              e.preventDefault()
              setOver(false)
              const f = e.dataTransfer.files?.[0]
              if (!disabled && isImage(f)) pick(f)
            }}
            className={`flex cursor-pointer flex-col items-center gap-2 rounded-2xl border-2 border-dashed px-4 py-8 text-center transition-colors ${
              disabled ? 'cursor-not-allowed opacity-50' : ''
            } ${
              over
                ? 'border-emerald-500 bg-emerald-50'
                : card.required
                  ? 'border-emerald-300 bg-emerald-50/40 hover:bg-emerald-50'
                  : 'border-slate-300 hover:bg-bubble'
            }`}
          >
            <span className={`flex h-14 w-14 items-center justify-center rounded-full ${card.required ? 'bg-emerald-100 text-emerald-700' : 'bg-slate-100 text-slate-500'}`}>
              <Icon name="pill" className="h-7 w-7" />
            </span>
            <p className="font-medium text-slate-800">{card.heading}</p>
            <p className="text-sm text-slate-500">{card.desc}</p>
            <div className="mt-2 flex flex-wrap justify-center gap-2">
              <span
                className={`rounded-lg px-4 py-2 text-sm font-medium ${
                  card.required ? 'bg-emerald-600 text-white' : 'border border-emerald-300 bg-emerald-50 text-emerald-800'
                }`}
              >
                파일 선택
              </span>
              <button
                type="button"
                disabled={disabled}
                onClick={(e) => {
                  e.stopPropagation()
                  camera.current?.click()
                }}
                className="rounded-lg border border-slate-300 bg-panel px-4 py-2 text-sm font-medium text-slate-700 sm:hidden"
              >
                직접 촬영하기
              </button>
            </div>
          </div>
          <p className="text-center text-xs text-slate-500">{card.foot}</p>
        </>
      ) : (
        <button
          type="button"
          onClick={() => input.current?.click()}
          disabled={disabled}
          className="flex h-40 w-full items-center justify-center rounded border border-dashed border-slate-300 bg-slate-50 text-sm text-slate-500 hover:bg-slate-100 disabled:opacity-50"
        >
          사진 고르기
        </button>
      )}
    </div>
  )
}

// 앞면·뒷면에서 읽은 값을 한 줄로 ('앞면 타원형·주황 / 뒷면 타원형·주황', 뒷면이 없으면 '타원형·주황')
function sidesText(front, back, hasBack, blank = '읽지 못함') {
  if (!hasBack) return front || blank
  return `앞면 ${front || blank} / 뒷면 ${back || blank}`
}
const lookText = (look) => [look?.shape, look?.color].filter(Boolean).join('·')

// 진행 상황 (사용자 요청 2026-12-31, 약 봉투와 같은 모양): 끝난 단계 옆에는 읽은 결과를, 약 찾기에는 무엇으로 찾는지를 보여 준다.
// 알약은 다 찾기 전에는 약 이름을 모르므로 이름 대신 찾는 기준(각인·모양·색)을 적는다
function PillProgress({ state, hasBack }) {
  const { step, stepSince, look, lookError, imprint, imprintError, read } = state
  const sides = hasBack ? '앞면·뒷면' : '앞면'
  const doneLook = lookError ? '읽지 못했어요' : look && sidesText(lookText(look.front), lookText(look.back), hasBack)
  const doneImprint = imprintError
    ? '읽지 못했어요'
    : read && sidesText(read.front, read.back, hasBack, '읽은 글자 없음')
  const prints = [imprint?.front, hasBack && imprint?.back].filter(Boolean).map((t) => `'${t}'`).join(', ')
  const basis = [prints && `각인 ${prints}`, lookText(look?.front)].filter(Boolean).join(' · ')
  const steps = [
    { key: 'prepare', label: '사진 준비' },
    {
      key: 'look',
      label: '모양·색 읽기',
      failed: Boolean(lookError),
      detail: step === 'look' ? (sec) => `${sides} 사진을 살펴보는 중… ${sec}초` : doneLook,
    },
    {
      key: 'imprint',
      label: '각인 읽기',
      failed: Boolean(imprintError),
      detail: step === 'imprint' ? (sec) => `${sides}에 새겨진 글자를 읽는 중… ${sec}초` : doneImprint,
    },
    {
      key: 'search',
      label: '약 찾기',
      detail: (sec) => `식약처 낱알식별 자료에서 찾는 중… ${sec}초`,
      note: basis && `${basis} 알약 찾는 중`,
    },
  ]
  return <StepProgress steps={steps} current={step} since={stepSince} />
}

function LookTable({ front, back }) {
  // 분할선은 식약처 표기('-' 한 줄, '+' 십자)로 오므로 화면에서는 말로 바꿔 보여 준다 ('-'가 빈칸처럼 보였음)
  const show = (look, key) => {
    const value = look?.[key]
    if (!value) return <span className="text-slate-400">읽지 못함</span>
    return key === 'line' ? LINE_LABELS[value] ?? value : value
  }
  return (
    <table className="w-full text-sm">
      <thead>
        <tr className="text-left text-slate-500">
          <th className="py-1 font-normal" />
          <th className="py-1 font-normal">앞면</th>
          {back && <th className="py-1 font-normal">뒷면</th>}
        </tr>
      </thead>
      <tbody>
        {FIELDS.map(([key, label]) => (
          <tr key={key} className="border-t border-slate-100">
            <td className="py-1 text-slate-500">{label}</td>
            <td className="py-1">{show(front, key)}</td>
            {back && <td className="py-1">{show(back, key)}</td>}
          </tr>
        ))}
      </tbody>
    </table>
  )
}

// 각인 확인·고치기. AI가 못 읽었으면 빈칸이라 직접 넣는다. 고치면 약 찾기만 다시 한다
function ImprintEditor({ imprint, hasBack, onChange, onSearch, busy, edited }) {
  const field = (key, label) => (
    <label className="flex flex-1 flex-col gap-1 text-sm">
      <span className="text-slate-500">{label}</span>
      <input
        value={imprint[key] ?? ''}
        maxLength={40}
        onChange={(e) => onChange({ ...imprint, [key]: e.target.value })}
        placeholder="각인이 없으면 비워 두세요"
        className="rounded border border-slate-300 px-2 py-1"
      />
    </label>
  )
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        onSearch()
      }}
      className="space-y-2"
    >
      <p className="font-semibold">각인 (알약에 새겨진 글자)</p>
      <p className="text-sm text-slate-500">AI가 읽은 각인이에요. 알약과 같은지 확인하고, 다르거나 비어 있으면 고쳐 주세요.</p>
      <div className="flex flex-col gap-2 sm:flex-row">
        {field('front', '앞면 각인')}
        {hasBack && field('back', '뒷면 각인')}
      </div>
      <button className={buttonClass} disabled={busy || !edited}>
        이 각인으로 다시 찾기
      </button>
    </form>
  )
}

function Chip({ children, ok }) {
  return (
    <span className={`rounded-full px-2 py-0.5 text-xs ${ok ? 'bg-emerald-50 text-emerald-700' : 'bg-slate-100 text-slate-500'}`}>
      {ok ? '✔ ' : '✕ '}
      {children}
    </span>
  )
}

// onPick이 있으면(채팅의 알약 창) 후보를 하나 고르는 칸을 붙인다
function Candidate({ c, picked = false, onPick = null }) {
  const prints = [c.print_front, c.print_back].filter(Boolean).join(' / ') || '없음'
  const colors = [c.color_front, c.color_back].filter(Boolean).join(' / ')
  const Row = onPick ? 'label' : 'div'
  return (
    <li className={`border-t border-slate-100 first:border-t-0 ${picked ? 'bg-emerald-50/60' : ''}`}>
    <Row className={`flex gap-3 py-3 ${onPick ? 'cursor-pointer px-1' : ''}`}>
      {onPick && (
        <input type="radio" name="pill-candidate" checked={picked} onChange={onPick} className="mt-1 h-4 w-4 shrink-0 accent-emerald-600" aria-label={`${c.item_name} 고르기`} />
      )}
      <div className="flex min-w-0 flex-1 flex-col gap-3 min-[400px]:flex-row">
      {c.image_url ? (
        <img src={c.image_url} alt={c.item_name} className="h-16 w-28 shrink-0 rounded border border-slate-100 object-contain" loading="lazy" />
      ) : (
        <div className="flex h-16 w-28 shrink-0 items-center justify-center rounded bg-slate-50 text-xs text-slate-400">사진 없음</div>
      )}
      <div className="min-w-0 flex-1 space-y-1">
        <div className="flex flex-wrap items-baseline gap-2">
          <p className="font-medium text-slate-900">{c.item_name}</p>
          <span className="text-sm font-semibold text-emerald-700">일치도 {c.score}%</span>
        </div>
        <p className="text-xs text-slate-500">
          {c.entp_name} · 각인 {prints} · {c.drug_shape} · {colors} · {c.form_name}
        </p>
        <div className="flex flex-wrap gap-1">
          {c.matched.map((m) => <Chip key={m} ok>{m}</Chip>)}
          {c.different.map((m) => <Chip key={m}>{m}</Chip>)}
        </div>
      </div>
      </div>
    </Row>
    </li>
  )
}

// 질문에 쓸 이름: 식약처 이름의 괄호 속 성분은 뗀다 (약 봉투 창과 같은 규칙)
const askName = (name) => name.replace(/\s*[(_].*$/, '').trim() || name

// inModal: 채팅의 알약 창 안 (제목은 창이 보여 줌, 왼쪽 사진 / 오른쪽 결과). embedded: 알약·약봉투 검색 화면(PhotoSearch) 안 (제목은 그 화면이 보여 줌). onAsk: 고른 후보로 채팅에 질문 — 있으면 후보마다 고르는 칸과
// '이 약으로 질문하기'를 보여 준다 (사용자 결정 2026-12-29). beforeAnalyze: 분석 전에 부르고 false면 분석하지 않는다 (채팅은 건강정보 동의)
export default function PillPhoto({ inModal = false, embedded = false, onAsk = null, beforeAnalyze = null } = {}) {
  // 사진·고른 모양·진행 단계·결과는 화면 밖(hooks/pillAnalysis)에 둔다
  const state = usePillAnalysis()
  const { front, back } = state
  const busy = state.step !== null
  // 채팅 창에서 고른 후보 (item_seq)와 질문을 남기는 중·실패
  const [picked, setPicked] = useState(null)
  const [asking, setAsking] = useState(false)
  const [askError, setAskError] = useState(null)

  // 사진이나 고른 부분을 바꾸면 앞 결과는 지운다 (다른 사진의 결과가 남지 않게). 새 사진이면 고른 부분도 지운다
  const side = (which) => ({
    onChange: (file) => setPillPhoto(which, file),
    onBox: (box) => setPillBox(which, box),
  })

  const ready = front.file && front.box && (!back.file || back.box)
  const hasBack = Boolean(back.file) || state.hadBack

  async function analyze(e) {
    e.preventDefault()
    if (beforeAnalyze && !(await beforeAnalyze())) return
    startPillAnalysis()
  }

  const { look, imprint, found } = state
  // 후보가 바뀌면(각인을 고쳐 다시 찾음·새 분석) 고른 후보는 지운다
  useEffect(() => {
    setPicked(null)
    setAskError(null)
  }, [found])
  const edited = imprint && (imprint.front !== state.read?.front || (hasBack && imprint.back !== state.read?.back))
  const sameScores = found && found.candidates.length >= 5 && found.candidates.every((c) => c.score === found.candidates[0].score)
  // 각인 없이 모양·색만으로 찾았는데 후보가 모두 같은 점수면, 목록은 이름 순서일 뿐이라 보여 주지 않는다
  // (실측: 주황 타원형 1,012개가 모두 35점 → '가'로 시작하는 약 5개가 후보처럼 보임. 각인 F7을 넣으면 아진팜정 88점 1위)
  const guessOnly = found && found.no_imprint && sameScores
  // AI가 읽은 각인이 비었는지 (사용자가 지운 것과 구분)
  const aiBlank = state.read && !state.read.front && !(hasBack && state.read.back)
  const hasResult = Boolean(look || imprint || found)
  // 채팅 창: 분석이 끝난 뒤에는 왼쪽 사진을 고칠 수 없게 '분석한 사진'으로만 보여 준다 (바꾸려면 '새로 분석하기').
  const analyzed = inModal && hasResult && !busy && Boolean(front.file)
  const pickedCandidate = found?.candidates.find((c) => c.item_seq === picked) ?? null

  function restart() {
    if (window.confirm('분석 결과가 사라져요. 처음으로 돌아갈까요?')) clearPillAnalysis()
  }

  // 고른 후보로 질문: 사진(앞면 원본 — 서버가 보기용으로 줄여 chat_photos에)과 고른 약(chat_messages)을 대화에 남기고 묻는다
  async function ask() {
    if (!pickedCandidate || asking) return
    setAsking(true)
    setAskError(null)
    const c = pickedCandidate
    const prints = [c.print_front, c.print_back].filter(Boolean).join(' / ')
    try {
      await onAsk({
        file: front.file,
        card: { kind: 'pill', drugs: [{ name: c.item_name, imprint: prints || null }] },
        names: [askName(c.item_name)],
      })
    } catch (err) {
      setAskError(err.message ?? '질문을 남기지 못했어요. 다시 눌러 주세요.')
    } finally {
      setAsking(false)
    }
  }

  // 채팅 알약 창 (사용자 요청 2026-12-29): 약 봉투 창처럼 처음엔 버튼만 — 사진을 고르면 그 아래에 사진·모양 고르기가 나온다
  const frontOpen = useRef(null)
  const backOpen = useRef(null)
  const outlineBtn = 'rounded border px-4 py-2 text-sm font-medium disabled:opacity-50'
  const photos = (
    <form onSubmit={analyze} className="space-y-3">
      <div className="flex flex-wrap gap-2">
        {busy ? (
          // '분석 취소': 분석을 멈추고 고른 사진까지 지워 사진을 넣기 전 화면으로 (약 봉투와 같음)
          <button type="button" onClick={clearPillAnalysis} className={`${outlineBtn} border-slate-300 bg-white text-slate-700 hover:bg-slate-50`}>
            분석 취소
          </button>
        ) : analyzed ? (
          <button type="button" onClick={restart} className={`${outlineBtn} border-slate-300 bg-white text-slate-700 hover:bg-slate-50`}>
            새로 분석하기
          </button>
        ) : (
          <>
            <button type="button" onClick={() => frontOpen.current?.()} className={`${outlineBtn} border-emerald-600 bg-white text-emerald-700 hover:bg-emerald-50`}>
              {front.file ? '앞면 사진 바꾸기' : '앞면 사진 업로드'}
            </button>
            <button type="button" onClick={() => backOpen.current?.()} className={`${outlineBtn} border-slate-300 bg-white text-slate-700 hover:bg-slate-50`}>
              {back.file ? '뒷면 사진 바꾸기' : '뒷면 사진 업로드(선택)'}
            </button>
            <button className={buttonClass} disabled={!ready}>분석</button>
          </>
        )}
      </div>
      {!busy && !analyzed && !front.file && <p className="text-sm text-slate-500">알약 앞면 사진을 골라 주세요.</p>}
      {!ready && front.file && !analyzed && <p className="text-xs text-amber-700">알약을 모양에 맞게 감싸야 분석할 수 있어요.</p>}
      {analyzed && <p className="text-sm font-semibold text-slate-700">분석한 사진</p>}
      {/* 앞면·뒷면은 나란히 (창이 좁으면 위아래) */}
      <div className="grid gap-3 @xl:grid-cols-2">
        <PhotoPicker label="앞면" {...front} {...side('front')} disabled={busy || analyzed} compact openRef={frontOpen} />
        <PhotoPicker label="뒷면" {...back} {...side('back')} disabled={busy || analyzed} compact openRef={backOpen} />
      </div>
    </form>
  )

  const results = (
    <>
      {busy && <PillProgress state={state} hasBack={hasBack} />}
      <ErrorMessage error={state.error} />
      {inModal && front.file && !hasResult && !busy && !state.error && (
        <p className="rounded-lg border border-dashed border-slate-300 bg-white p-4 text-sm text-slate-500">
          알약을 모양에 맞게 감싼 뒤 '분석'을 누르면 여기에 결과가 나와요.
        </p>
      )}
      {(look || state.lookError) && (
        <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
          <p className="font-semibold">사진에서 읽은 생김새</p>
          {look ? (
            <LookTable front={look.front} back={look.back} />
          ) : (
            <p className="text-sm text-amber-700">모양·색을 읽지 못했어요. 각인으로만 찾아요. ({state.lookError.message})</p>
          )}
          {look?.brightened && <p className="text-xs text-slate-500">사진이 어두워 밝기를 조금 올려 읽었어요.</p>}
        </div>
      )}
      {imprint && (
        <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
          {state.imprintError && (
            <p className="text-sm text-amber-700">각인을 읽지 못했어요. 알약에 적힌 글자를 직접 넣어 주세요. ({state.imprintError.message})</p>
          )}
          <ImprintEditor
            imprint={imprint}
            hasBack={hasBack}
            onChange={setImprint}
            onSearch={() => searchPill()}
            busy={busy}
            edited={edited || (!found && (imprint.front || imprint.back))}
          />
        </div>
      )}
      {found && (
        <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
          {found.empty_data && (
            <p className="rounded border border-amber-200 bg-amber-50 p-2 text-sm text-amber-800">
              식약처 낱알식별 자료를 아직 받지 않았어요. {found.refreshing ? '지금 받고 있으니 1~2분 뒤 다시 찾아 주세요.' : ''}
            </p>
          )}
          {!found.empty_data && found.refreshing && (
            <p className="text-sm text-slate-500">식약처 자료가 7일이 지나 새로 받고 있어요. 지금 결과는 그대로 볼 수 있어요.</p>
          )}
          {guessOnly && (
            <div className="space-y-1 rounded border border-amber-300 bg-amber-50 p-3 text-amber-900">
              <p className="font-semibold">{aiBlank ? 'AI가 각인을 읽지 못했어요.' : '각인이 비어 있어요.'}</p>
              <p className="text-sm">
                {aiBlank ? '새긴 글자는 바탕과 색이 같아 AI가 잘 못 읽을 때가 있어요. ' : ''}
                모양·색이 같은 약이 너무 많아서(모두 같은 점수) 후보를 고를 수 없어요. 알약에 보이는 글자를 위 각인 칸에 넣고 '이 각인으로 다시 찾기'를 눌러 주세요.
              </p>
            </div>
          )}
          {found.no_imprint && !guessOnly && (
            <p className="text-sm text-amber-700">
              각인 없이 모양·색으로만 찾아서 정확하지 않아요. 알약에 글자가 있으면 위 각인 칸에 넣어 주세요.
            </p>
          )}
          {!found.no_imprint && found.low_score && found.candidates.length > 0 && (
            <p className="text-sm text-amber-700">맞는 약을 찾지 못했을 수 있어요. 각인이 알약과 같은지 확인해 주세요.</p>
          )}
          {!guessOnly && (
            <>
              <p className="font-semibold">찾은 약 후보 {found.candidates.length}개</p>
              {onAsk && found.candidates.length > 0 && <p className="text-sm text-slate-500">알약과 같은 약을 하나 골라 질문할 수 있어요.</p>}
              {found.candidates.length > 0 ? (
                <ul>
                  {found.candidates.map((c) => (
                    <Candidate
                      key={c.item_seq}
                      c={c}
                      picked={picked === c.item_seq}
                      onPick={onAsk && !busy ? () => setPicked(c.item_seq) : null}
                    />
                  ))}
                </ul>
              ) : (
                <p className="text-sm text-slate-500">맞는 약을 찾지 못했어요.</p>
              )}
              <p className="rounded border border-amber-200 bg-amber-50 p-3 text-sm text-amber-800">
                사진으로 찾은 후보예요. 일치도가 높아도 각인이 다르면 다른 약이에요. 같은 약인지 꼭 약사에게 확인하세요.
              </p>
              {onAsk && found.candidates.length > 0 && (
                <div className="space-y-2">
                  {askError && <p className="text-sm text-red-600">{askError}</p>}
                  <button type="button" className={buttonClass} disabled={!pickedCandidate || asking || busy} onClick={ask}>
                    {asking ? '남기는 중…' : '이 약으로 질문하기'}
                  </button>
                  {!pickedCandidate && <p className="text-xs text-slate-500">위 후보 중 하나를 골라 주세요.</p>}
                </div>
              )}
            </>
          )}
        </div>
      )}
    </>
  )

  if (inModal) {
    // 창 너비로 나눈다 (화면 너비가 아니라) — 넓은 모니터라도 대화 목록 때문에 채팅 칸이 좁으면 위·아래로 쌓는다
    return (
      <div className="@container">
        <div className="space-y-3">
          <p className="text-sm text-slate-500">
            알약 사진을 고르고 모양에 맞게 감싼 뒤 '분석'을 눌러 주세요. 같은 약을 골라 '이 약으로 질문하기'를 누를 수 있어요.
          </p>
          {/* 위에 사진, 아래에 결과 (사용자 요청 2026-12-29) */}
          {photos}
          <div className="space-y-4">{results}</div>
        </div>
      </div>
    )
  }

  // 알약·약봉투 검색 화면의 모양 (사용자가 준 UI 시안을 지금 기능에 맞춤 2026-12-29): 촬영 팁 띠 → 앞면·뒷면 카드 → 아래 띠(저장 안내 + 분석 버튼) → 결과
  const pageButton = busy ? (
    <button type="button" onClick={clearPillAnalysis}
      className="rounded-xl border border-slate-300 bg-panel px-6 py-3 text-sm font-medium text-slate-700 hover:bg-bubble">
      분석 취소
    </button>
  ) : (
    <div className="flex flex-wrap justify-end gap-2">
      {(hasResult || front.file) && (
        <button type="button" onClick={() => (hasResult ? restart() : clearPillAnalysis())}
          className="rounded-xl border border-slate-300 bg-panel px-4 py-3 text-sm font-medium text-slate-700 hover:bg-bubble">
          새로 분석하기
        </button>
      )}
      <button disabled={!ready}
        className="rounded-xl bg-emerald-600 px-6 py-3 text-sm font-semibold text-white shadow-sm hover:bg-emerald-700 disabled:opacity-50">
        분석 시작하기 →
      </button>
    </div>
  )

  return (
    <div className="space-y-5">
      {!embedded && <PageTitle>알약 사진으로 약 찾기</PageTitle>}
      <div className="rounded-2xl border border-emerald-100 bg-emerald-50/60 px-5 py-4">
        <p className="font-semibold text-slate-800">💡 촬영 팁: 밝은 곳에서 흔들리지 않게, 알약의 각인(글자)이 정면을 향하도록 찍어 주세요.</p>
        <p className="mt-1 text-sm text-slate-500">
          ※ 사진을 고른 뒤 알약을 모양(원형·타원형·캡슐형)에 맞게 감싸야 분석할 수 있어요. 알약 한 알만 가까이 찍을수록 잘 읽어요.
        </p>
      </div>
      <form onSubmit={analyze} className="space-y-4">
        <div className="grid items-start gap-5 lg:grid-cols-2">
          <PhotoPicker
            label="앞면 (필수)"
            {...front}
            {...side('front')}
            disabled={busy}
            card={{
              title: '앞면',
              required: true,
              heading: '알약 앞면 사진 올리기',
              desc: '사진을 여기에 끌어다 놓거나 눌러서 골라 주세요',
              foot: 'JPG · PNG · HEIC(아이폰), 최대 10MB',
            }}
          />
          <PhotoPicker
            label="뒷면 (선택)"
            {...back}
            {...side('back')}
            disabled={busy}
            card={{
              title: '뒷면',
              required: false,
              heading: '알약 뒷면 사진 올리기 (선택)',
              desc: '뒷면에 다른 각인이나 무늬가 있으면 더해 주세요',
              foot: '앞면 각인만으로 약이 여러 개일 때 도움이 돼요',
            }}
          />
        </div>
        <div className="flex flex-col gap-3 rounded-2xl border border-slate-200 bg-panel px-4 py-3 sm:flex-row sm:items-center sm:justify-between">
          <p className="flex items-center gap-2 text-sm text-slate-500">
            <span aria-hidden>🔒</span>
            {!ready && front.file
              ? <span className="text-amber-700">알약을 모양에 맞게 감싸야 분석할 수 있어요.</span>
              : '분석한 사진은 보기용으로 줄여 내 계정에만 저장해요.'}
          </p>
          {pageButton}
        </div>
      </form>
      {results}
    </div>
  )
}
