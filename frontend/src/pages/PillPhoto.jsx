import { useEffect, useId, useRef, useState } from 'react'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import { findPillCandidates, readPillImprint, readPillLook } from '../api'
import { buttonClass } from '../styles/classes.js'
import { cropShape, toJpegIfHeic } from '../utils/image.js'

// 알약 사진으로 약 찾기 (사용자 결정 2026-12-22): 앞면(필수)·뒷면(선택) 사진에서 알약 한 알을 모양(원형·타원형·캡슐형)으로 감싸면(필수)
// ① Qwen3.5-4B가 모양·색을 읽어 먼저 보여 주고 → ② 같은 모델에 각인을 따로 묻고 → ③ 식약처 낱알식별 정보에서 후보를 찾는다.
// 각인은 사용자가 확인·고칠 수 있고, 고치면 ③만 다시 부른다 (AI를 다시 부르지 않음). 사진은 서버에 저장하지 않는다.
// 상태는 이 화면 안에만 둔다 (다른 화면에 갔다 오면 처음부터)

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
    return { ...s, kind, rx: r, ry: r, angle: 0 }
  }
  if (s.kind === 'round') return { ...s, kind, ry: s.rx * 0.6 }
  return { ...s, kind }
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

// 원형 알약의 '글자 위쪽' 표시 (▲) — 각인 글자의 위쪽을 가리키게 돌려 맞추면 그만큼 세워 보낸다
function UpMark({ s }) {
  const deg = (s.angle * 180) / Math.PI
  const r = s.rx
  return (
    <g transform={`translate(${s.cx} ${s.cy}) rotate(${deg})`}>
      <polygon points={`0,${-r * 0.95} ${-r * 0.12},${-r * 0.75} ${r * 0.12},${-r * 0.75}`} fill="#34d399" stroke="white" strokeWidth="1" vectorEffect="non-scaling-stroke" />
    </g>
  )
}

// 사진을 고르고, 알약 모양을 골라 사진 위에서 끌어 알약 한 알을 감싼다.
// 모양 안을 끌면 옮기고, 초록 점을 끌면 가로·세로 크기를, ↻를 끌면 기울기를 바꾸고, 모양 밖을 끌면 새로 그린다.
// 고른 부분만 원본 해상도로 잘라 보낸다 — 사진 전체를 보내면 서버가 1024px로 줄여 각인이 작아짐 (실측)
function PhotoPicker({ label, file, box, onChange, onBox, disabled }) {
  const input = useRef(null)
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
          // 원형은 모양으로 기울기를 알 수 없어 ↻로 '글자 위쪽'(▲)을 맞춘다
          { key: 'rotate', ...rotateHandle(shown), cls: 'bg-sky-500 cursor-grab', text: '↻' },
        ]
      : []
  return (
    <div className="flex-1 space-y-2 rounded-lg border border-slate-200 bg-white p-3">
      <p className="text-sm font-medium text-slate-700">{label}</p>
      <input
        ref={input}
        type="file"
        accept="image/*"
        className="hidden"
        onChange={(e) => {
          const f = e.target.files[0] ?? null
          e.target.value = ''
          pick(f)
        }}
      />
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
                  {shown.kind === 'round' && <UpMark s={shown} />}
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
              ? box.kind === 'round'
                ? '✔ 고른 모양 안쪽만 보내요 (바깥은 지워요). 안을 끌면 옮기고, 초록 점으로 크기를 맞춰요. 각인 글자가 기울어져 있으면 ↻로 ▲가 글자의 위쪽을 가리키게 돌려 주세요.'
                : '✔ 고른 모양 안쪽만 보내요 (바깥은 지워요). 안을 끌면 옮기고, 초록 점으로 크기를, ↻로 기울기를 알약에 맞춰요. 기울어진 알약은 똑바로 세워서 읽어요.'
              : '알약 모양(원형·타원형·캡슐형)을 고르고, 사진 위에서 끌어 알약 한 알을 감싸 주세요. 그다음 알약 테두리에 딱 맞게 크기와 기울기를 맞춰 주세요.'}
          </p>
          {!disabled && (
            <div className="flex gap-3 text-xs text-slate-500">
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

// 지금 하는 단계와 지난 초 (처음엔 모델을 올리거나, 채팅 답이 끝나기를 기다리면 더 걸린다)
function Elapsed({ text }) {
  const [sec, setSec] = useState(0)
  useEffect(() => {
    const started = Date.now()
    const t = setInterval(() => setSec(Math.floor((Date.now() - started) / 1000)), 1000)
    return () => clearInterval(t)
  }, [text])
  return (
    <p className="rounded border border-slate-200 bg-white p-3 text-sm text-slate-600">
      {text} {sec}초
    </p>
  )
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

function Candidate({ c }) {
  const prints = [c.print_front, c.print_back].filter(Boolean).join(' / ') || '없음'
  const colors = [c.color_front, c.color_back].filter(Boolean).join(' / ')
  return (
    <li className="flex flex-col gap-3 border-t min-[400px]:flex-row border-slate-100 py-3 first:border-t-0">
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
    </li>
  )
}

const EMPTY = { step: null, look: null, lookError: null, imprint: null, imprintError: null, read: null, found: null, error: null }

export default function PillPhoto() {
  // 면마다 { file, box } — box는 고른 알약 모양 (꼭 골라야 분석함)
  const [front, setFront] = useState({ file: null, box: null })
  const [back, setBack] = useState({ file: null, box: null })
  // step: 'look' | 'imprint' | 'search' | null. read는 AI가 읽은 각인(고쳤는지 견줄 때), imprint는 화면의 각인 칸
  const [state, setState] = useState(EMPTY)
  const busy = state.step !== null

  // 사진이나 고른 부분을 바꾸면 앞 결과는 지운다 (다른 사진의 결과가 남지 않게). 새 사진이면 고른 부분도 지운다
  function side(setter) {
    return {
      onChange: (file) => {
        setter({ file, box: null })
        setState(EMPTY)
      },
      onBox: (box) => {
        setter((prev) => ({ ...prev, box }))
        setState(EMPTY)
      },
    }
  }

  const ready = front.file && front.box && (!back.file || back.box)
  const hasBack = Boolean(back.file)
  const patch = (p) => setState((s) => ({ ...s, ...p }))

  // ③ 약 찾기 (AI 없음). 겉모습을 못 읽었으면 각인만으로
  async function search(look, imprint) {
    patch({ step: 'search', error: null })
    const withImprint = (l, text) => ({ shape: '', color: '', line: '', form: '', ...l, imprint: text ?? '' })
    try {
      const found = await findPillCandidates(
        withImprint(look?.front, imprint.front),
        hasBack ? withImprint(look?.back, imprint.back) : null,
      )
      patch({ step: null, found })
    } catch (error) {
      patch({ step: null, error })
    }
  }

  async function analyze(e) {
    e.preventDefault()
    setState({ ...EMPTY, step: 'look' })
    let f, b
    try {
      ;[f, b] = await Promise.all([cropShape(front.file, front.box), hasBack ? cropShape(back.file, back.box) : null])
    } catch (error) {
      return setState({ ...EMPTY, error })
    }
    // ① 겉모습 — 실패해도 각인은 읽어 본다. 너무 어두운 사진이면 각인도 못 읽으니 멈춘다
    let look = null
    try {
      look = await readPillLook(f.file, b?.file)
      patch({ look, step: 'imprint' })
    } catch (error) {
      if (error.code === 'PHOTO_TOO_DARK') return setState({ ...EMPTY, error })
      patch({ lookError: error, step: 'imprint' })
    }
    // ② 각인 — 실패하면 빈칸으로 두고 직접 넣게 한다
    let imprint = { front: '', back: '' }
    try {
      const res = await readPillImprint(f.file, b?.file, { front: f.turned, back: b?.turned })
      imprint = { front: res.front ?? '', back: res.back ?? '' }
    } catch (error) {
      patch({ imprintError: error })
    }
    patch({ imprint, read: imprint })
    if (!look && !imprint.front && !imprint.back) {
      // 둘 다 못 읽었으면 찾을 기준이 없다 — 각인을 직접 넣으면 찾을 수 있다
      return patch({ step: null })
    }
    await search(look, imprint)
  }

  const { look, imprint, found } = state
  const edited = imprint && (imprint.front !== state.read?.front || (hasBack && imprint.back !== state.read?.back))
  const sameScores = found && found.candidates.length >= 5 && found.candidates.every((c) => c.score === found.candidates[0].score)
  // 각인 없이 모양·색만으로 찾았는데 후보가 모두 같은 점수면, 목록은 이름 순서일 뿐이라 보여 주지 않는다
  // (실측: 주황 타원형 1,012개가 모두 35점 → '가'로 시작하는 약 5개가 후보처럼 보임. 각인 F7을 넣으면 아진팜정 88점 1위)
  const guessOnly = found && found.no_imprint && sameScores
  // AI가 읽은 각인이 비었는지 (사용자가 지운 것과 구분)
  const aiBlank = state.read && !state.read.front && !(hasBack && state.read.back)
  const stepText = {
    look: '모양·색을 읽는 중…',
    imprint: '각인을 읽는 중…',
    search: '약을 찾는 중…',
  }[state.step]
  return (
    <div className="max-w-3xl space-y-4">
      <PageTitle>알약 사진으로 약 찾기</PageTitle>
      <p className="text-sm text-slate-500">
        알약 한 알을 밝은 곳에서 가까이, 흔들리지 않게, 글자(각인)가 보이게 찍어 주세요. 사진을 고른 뒤 알약을 모양에 맞게 감싸야 분석할 수 있어요. 사진은 서버에 저장하지 않아요.
      </p>
      <form onSubmit={analyze} className="space-y-3">
        <div className="flex flex-col gap-3 sm:flex-row">
          <PhotoPicker label="앞면 (필수)" {...front} {...side(setFront)} disabled={busy} />
          <PhotoPicker label="뒷면 (선택)" {...back} {...side(setBack)} disabled={busy} />
        </div>
        <button className={buttonClass} disabled={!ready || busy}>
          {busy ? '분석 중…' : '분석'}
        </button>
        {!ready && front.file && <p className="text-xs text-amber-700">알약을 모양에 맞게 감싸야 분석할 수 있어요.</p>}
      </form>
      {stepText && <Elapsed text={stepText} />}
      <ErrorMessage error={state.error} />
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
            onChange={(v) => patch({ imprint: v })}
            onSearch={() => search(look, imprint)}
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
              {found.candidates.length > 0 ? (
                <ul>{found.candidates.map((c) => <Candidate key={c.item_seq} c={c} />)}</ul>
              ) : (
                <p className="text-sm text-slate-500">맞는 약을 찾지 못했어요.</p>
              )}
              <p className="rounded border border-amber-200 bg-amber-50 p-3 text-sm text-amber-800">
                사진으로 찾은 후보예요. 일치도가 높아도 각인이 다르면 다른 약이에요. 같은 약인지 꼭 약사에게 확인하세요.
              </p>
            </>
          )}
        </div>
      )}
    </div>
  )
}
