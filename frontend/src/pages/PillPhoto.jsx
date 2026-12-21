import { useEffect, useRef, useState } from 'react'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import { identifyPill } from '../api'
import { buttonClass } from '../styles/classes.js'
import { cropImage, toJpegIfHeic } from '../utils/image.js'

// 알약 사진으로 약 찾기 (사용자 승인 계획): 앞면(필수)·뒷면(선택) 사진 → Qwen2.5-VL이 각인·모양·색을 읽고
// 식약처 낱알식별 정보에서 일치도 순으로 후보를 보여 준다. 사진은 서버에 저장하지 않는다.
// 상태는 이 화면 안에만 둔다 (다른 화면에 갔다 오면 처음부터)

const FIELDS = [
  ['imprint', '각인'],
  ['shape', '모양'],
  ['color', '색'],
  ['line', '분할선'],
  ['form', '제형'],
]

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

// 너무 작게 그린 네모는 고르지 않은 것으로 본다 (사진 크기에 대한 비율)
const MIN_BOX = 0.03

// 사진을 고르고, 사진 위에서 끌어 알약 하나를 네모로 고른다 (box: 사진 크기 비율 {x, y, w, h}).
// 고른 부분만 원본 해상도로 잘라 보낸다 — 사진 전체를 보내면 서버가 1024px로 줄여 각인이 작아짐 (실측: MXD를 못 읽음)
function PhotoPicker({ label, file, box, onChange, onBox, disabled }) {
  const input = useRef(null)
  const frame = useRef(null)
  const start = useRef(null)
  const [draft, setDraft] = useState(null)
  // 아이폰 사진(HEIC)을 JPG로 바꾸는 중·실패 안내
  const [prep, setPrep] = useState({ busy: false, error: null })
  const url = usePreview(file)

  async function pick(f) {
    if (!f) return onChange(null)
    setPrep({ busy: true, error: null })
    try {
      onChange(await toJpegIfHeic(f))
      setPrep({ busy: false, error: null })
    } catch {
      setPrep({ busy: false, error: '사진을 열지 못했어요. JPG나 PNG 사진으로 다시 골라 주세요.' })
    }
  }

  // 화면 좌표 → 사진 안 비율 (사진 밖으로 끌어도 사진 끝까지만)
  function point(e) {
    const r = frame.current.getBoundingClientRect()
    const clamp = (v) => Math.min(1, Math.max(0, v))
    return { x: clamp((e.clientX - r.left) / r.width), y: clamp((e.clientY - r.top) / r.height) }
  }
  function boxOf(a, b) {
    return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) }
  }
  function down(e) {
    if (disabled) return
    e.preventDefault()
    frame.current.setPointerCapture(e.pointerId)
    start.current = point(e)
    setDraft({ ...start.current, w: 0, h: 0 })
  }
  function move(e) {
    if (start.current) setDraft(boxOf(start.current, point(e)))
  }
  function up(e) {
    if (!start.current) return
    const b = boxOf(start.current, point(e))
    start.current = null
    setDraft(null)
    // 그냥 누르기만 했으면 앞에 고른 네모를 그대로 둔다
    if (b.w >= MIN_BOX && b.h >= MIN_BOX) onBox(b)
  }

  const shown = draft ?? box
  const pct = (v) => `${v * 100}%`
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
          <div className="flex justify-center rounded border border-slate-200 bg-slate-50 p-1">
            <div
              ref={frame}
              onPointerDown={down}
              onPointerMove={move}
              onPointerUp={up}
              onPointerCancel={() => {
                start.current = null
                setDraft(null)
              }}
              className={`relative inline-block touch-none select-none overflow-hidden ${disabled ? '' : 'cursor-crosshair'}`}
            >
              <img src={url} alt={label} draggable={false} className="block max-h-80 max-w-full" />
              {shown && (
                <div
                  className="pointer-events-none absolute border-2 border-emerald-400 shadow-[0_0_0_9999px_rgba(15,23,42,0.45)]"
                  style={{ left: pct(shown.x), top: pct(shown.y), width: pct(shown.w), height: pct(shown.h) }}
                />
              )}
            </div>
          </div>
          <p className={`text-xs ${box ? 'text-emerald-700' : 'text-amber-700'}`}>
            {box
              ? '✔ 고른 부분만 보내요. 다시 고르려면 사진 위에서 새로 끌어 주세요.'
              : '사진 위에서 끌어 알약 한 알을 네모로 골라 주세요. 각인을 훨씬 잘 읽어요.'}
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

// 찾는 동안 지난 초 (CPU에서 사진 한 장에 약 90초)
function Elapsed({ count }) {
  const [sec, setSec] = useState(0)
  useEffect(() => {
    const started = Date.now()
    const t = setInterval(() => setSec(Math.floor((Date.now() - started) / 1000)), 1000)
    return () => clearInterval(t)
  }, [])
  return (
    <p className="rounded border border-slate-200 bg-white p-3 text-sm text-slate-600">
      사진을 읽는 중… {sec}초 <span className="text-slate-400">(알약 부분만 고르면 한 장에 40초쯤, 사진 전체면 1분 30초쯤 · {count}장)</span>
    </p>
  )
}

function LookTable({ front, back }) {
  const show = (look, key) => look?.[key] || <span className="text-slate-400">읽지 못함</span>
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

export default function PillPhoto() {
  // 면마다 { file, box } — box는 고른 네모(없으면 사진 전체)
  const [front, setFront] = useState({ file: null, box: null })
  const [back, setBack] = useState({ file: null, box: null })
  const [state, setState] = useState({ loading: false, data: null, error: null })

  // 사진이나 고른 부분을 바꾸면 앞 결과는 지운다 (다른 사진의 결과가 남지 않게). 새 사진이면 고른 부분도 지운다
  function side(setter) {
    const clear = () => setState({ loading: false, data: null, error: null })
    return {
      onChange: (file) => {
        setter({ file, box: null })
        clear()
      },
      onBox: (box) => {
        setter((prev) => ({ ...prev, box }))
        clear()
      },
    }
  }

  // 고른 부분이 있으면 그 부분만 잘라 보낸다
  const toSend = ({ file, box }) => (file && box ? cropImage(file, box) : file)

  async function submit(e) {
    e.preventDefault()
    setState({ loading: true, data: null, error: null })
    try {
      const [f, b] = await Promise.all([toSend(front), toSend(back)])
      setState({ loading: false, data: await identifyPill(f, b), error: null })
    } catch (error) {
      setState({ loading: false, data: null, error })
    }
  }

  const data = state.data
  return (
    <div className="max-w-3xl space-y-4">
      <PageTitle>알약 사진으로 약 찾기</PageTitle>
      <p className="text-sm text-slate-500">
        알약 한 알을 밝은 곳에서 가까이, 글자(각인)가 보이게 찍어 주세요. 사진을 고른 뒤 알약 부분을 네모로 고르면 각인을 더 잘 읽어요. 사진은 서버에 저장하지 않아요.
      </p>
      <form onSubmit={submit} className="space-y-3">
        <div className="flex flex-col gap-3 sm:flex-row">
          <PhotoPicker label="앞면 (필수)" {...front} {...side(setFront)} disabled={state.loading} />
          <PhotoPicker label="뒷면 (선택)" {...back} {...side(setBack)} disabled={state.loading} />
        </div>
        <button className={buttonClass} disabled={!front.file || state.loading}>
          {state.loading ? '찾는 중…' : '약 찾기'}
        </button>
      </form>
      {state.loading && <Elapsed count={back.file ? 2 : 1} />}
      <ErrorMessage error={state.error} />
      {data && (
        <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
          <p className="font-semibold">사진에서 읽은 생김새</p>
          <LookTable front={data.front} back={data.back} />
          {data.empty_data && (
            <p className="rounded border border-amber-200 bg-amber-50 p-2 text-sm text-amber-800">
              식약처 낱알식별 자료를 아직 받지 않았어요. {data.refreshing ? '지금 받고 있으니 1~2분 뒤 다시 찾아 주세요.' : ''}
            </p>
          )}
          {!data.empty_data && data.refreshing && (
            <p className="text-sm text-amber-700">잘 맞는 약이 없어 식약처 자료를 새로 받고 있어요. 1~2분 뒤 다시 찾아 보세요.</p>
          )}
          {data.no_imprint && (
            <p className="text-sm text-amber-700">
              각인을 읽지 못해 모양·색으로만 찾았어요. 같은 모양·색인 약이 많아 정확하지 않아요. 알약 한 알만 네모로 고르거나, 각인이 보이게 다시 찍어 보세요.
            </p>
          )}
          <p className="pt-2 font-semibold">찾은 약 후보 {data.candidates.length}개</p>
          {data.candidates.length > 0 ? (
            <ul>{data.candidates.map((c) => <Candidate key={c.item_seq} c={c} />)}</ul>
          ) : (
            <p className="text-sm text-slate-500">맞는 약을 찾지 못했어요.</p>
          )}
          <p className="rounded border border-amber-200 bg-amber-50 p-3 text-sm text-amber-800">
            사진으로 찾은 후보예요. 같은 약인지 꼭 약사에게 확인하세요.
          </p>
        </div>
      )}
    </div>
  )
}
