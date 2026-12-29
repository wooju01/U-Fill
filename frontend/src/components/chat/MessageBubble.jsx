import { useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import { fetchChatPhoto } from '../../api/index.js'
import { ROUTES } from '../../constants/routes.js'
import { useTypewriter } from '../../hooks/useTypewriter.js'
import DrugNameLink from '../drug/DrugNameLink.jsx'
import { TraceFooter, ToolGroup, groupSteps } from './AgentTrace.jsx'
import PhotoConfirm from './PhotoConfirm.jsx'
import SourceList from './SourceList.jsx'
import PlaceMapCard from '../pharmacy/PlaceMapCard.jsx'
import PhotoModal from '../common/PhotoModal.jsx'

// 약을 통째로 물은 답변의 항목 이름 ('효능: …') — 굵게 보여 준다 (백엔드 chat_guard.OVERVIEW_LABELS와 같은 이름)
const OVERVIEW_LABEL = /^(효능|용법|먹으면 안 되는 사람|조심할 사람|흔한 부작용|드물지만 심한 부작용|꼭 알아 둘 것|같이 먹을 때 주의|임부·어린이·고령자):/
// 여러 약 답변의 약 이름 머리줄 ('[타이레놀]', 우리 약이면 '[[타이레놀](drug:3)]' — 이름을 누르면 약 상세 창)
const DRUG_HEAD = /^\[.+\]$/

// 굵은 글씨 '**…**' (짝이 맞는 것만. 답을 받는 중에 짝이 아직 없으면 별표가 잠깐 그대로 보인다)
const BOLD = /\*\*(.+?)\*\*/g
// 약 이름 링크 '[타론캡슐](drug:12)' — 백엔드가 만든 목록에만 붙는다(사람 약 번호). 누르면 약 상세 창
const DRUG_LINK = /\[([^[\]\n]+)\]\(drug:(\d+)\)/g

// 받는 중인 마지막 줄 끝의 덜 온 링크('[타론캡슐](dr')는 이름만 보여 준다
function trimPartialLink(text) {
  return text.replace(/\]\((?:d(?:r(?:u(?:g(?::\d*)?)?)?)?)?$/, '').replace(/\[(?=[^\]]*$)/, '')
}

function Links({ text, partial }) {
  const parts = []
  let last = 0
  for (const m of text.matchAll(DRUG_LINK)) {
    if (m.index > last) parts.push(text.slice(last, m.index))
    parts.push(
      <DrugNameLink key={`l${m.index}`} id={Number(m[2])} fullLink={false}>
        {m[1]}
      </DrugNameLink>,
    )
    last = m.index + m[0].length
  }
  if (last < text.length) parts.push(partial ? trimPartialLink(text.slice(last)) : text.slice(last))
  return parts
}

function Inline({ text, partial = false }) {
  const parts = []
  let last = 0
  for (const m of text.matchAll(BOLD)) {
    if (m.index > last) parts.push(<Links key={`t${last}`} text={text.slice(last, m.index)} />)
    parts.push(
      <strong key={m.index} className="font-semibold text-slate-900">
        <Links text={m[1]} />
      </strong>,
    )
    last = m.index + m[0].length
  }
  if (last < text.length) parts.push(<Links key={`t${last}`} text={text.slice(last)} partial={partial} />)
  return parts
}

// 답변 글: 줄마다 보여 주고, markdown 일부(굵은 글씨·'- ' 목록·'## ' 제목)만 해석한다.
// 백엔드가 만든 목록(내 약 목록·증상 근거)에 쓰고, HTML은 해석하지 않는다. cursor = 받는 중 표시(마지막 줄 끝)
function ReplyText({ text, cursor }) {
  const lines = text.split('\n')
  return lines.map((line, i) => {
    const end = i === lines.length - 1 ? cursor : null
    if (!line.trim()) return <div key={i} className="h-3" />
    const heading = line.match(/^#{1,3}\s+(.*)$/)
    if (heading) {
      return (
        <div key={i} className="mt-1 font-semibold text-slate-900">
          <Inline text={heading[1]} partial={!!end} />
          {end}
        </div>
      )
    }
    const bullet = line.match(/^\s*[-*•]\s+(.*)$/)
    if (bullet) {
      return (
        <div key={i} className="flex gap-2 pl-1">
          <span className="select-none text-emerald-600">•</span>
          <span className="min-w-0">
            <Inline text={bullet[1]} partial={!!end} />
            {end}
          </span>
        </div>
      )
    }
    const label = line.match(OVERVIEW_LABEL)
    const content = label ? (
      <>
        <strong className="font-semibold text-slate-900">{label[1]}</strong>
        <Inline text={line.slice(label[1].length)} partial={!!end} />
      </>
    ) : DRUG_HEAD.test(line) ? (
      <strong className="font-semibold text-emerald-800">
        [<Links text={line.slice(1, -1)} />]
      </strong>
    ) : (
      <Inline text={line} partial={!!end} />
    )
    return (
      <div key={i} className="whitespace-pre-wrap">
        {content}
        {end}
      </div>
    )
  })
}

// 말풍선 하나. 도우미 답변은 생각 과정 → 답변(타자 효과) → 근거 순서로 보여 준다.
// 약 이름 제안 ("혹시 이 약인가요?"). 누르면 그 이름으로 다시 묻는다
// 답 아래 화면 이동 버튼: 서버는 화면 이름(page)만 보내고 경로는 여기서 정한다
// 가져오기는 독립 화면이 없어 내 정보 안에 있으므로 ?import=1로 패널을 펼친 채 보낸다
const LINK_ROUTES = {
  medications: ROUTES.medications,
  medications_import: `${ROUTES.medications}?import=1`,
}

function PageLinks({ items }) {
  const links = items.filter((l) => LINK_ROUTES[l.page])
  if (links.length === 0) return null
  return (
    <div className="mt-3 flex flex-wrap gap-1.5">
      {links.map((l) => (
        <Link
          key={l.page}
          to={LINK_ROUTES[l.page]}
          className="rounded-full border border-emerald-300 bg-emerald-50 px-3 py-1 text-xs font-medium text-emerald-800 hover:bg-emerald-100"
        >
          {l.label} →
        </Link>
      ))}
    </div>
  )
}

// 답을 쓰기 전 AI의 생각. 생각하는 동안은 '생각하는 중…'과 흐린 글씨로 흘려 보여 주고,
// 끝나면 'N초 동안 생각함' 한 줄로 접는다 (누르면 펼침). 모델 원문이라 영어일 수 있고 안전 검사 전이다
function ReasoningBlock({ text, seconds, thinking }) {
  const [open, setOpen] = useState(false)
  const shown = thinking || open
  const secs = Math.max(1, Math.round(seconds ?? 0))
  return (
    <div className="my-2 border-l-2 border-gray-200 pl-3">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        disabled={thinking}
        className="flex items-center gap-1.5 text-sm text-gray-400 hover:text-gray-600 disabled:hover:text-gray-400"
      >
        <span className={`inline-block h-1.5 w-1.5 rounded-full ${thinking ? 'animate-pulse bg-emerald-400' : 'bg-gray-300'}`} />
        {thinking ? `생각하는 중… ${secs}초` : `${secs}초 동안 생각함`}
        {!thinking && <span className="text-xs">{open ? '▲' : '▼'}</span>}
      </button>
      {shown && (
        <div className="mt-1 max-h-60 overflow-y-auto whitespace-pre-wrap text-xs leading-relaxed text-gray-400">
          {text}
          {!thinking && <p className="mt-2 text-[11px] text-gray-300">AI가 답을 쓰기 전에 한 생각 그대로예요 (영어일 수 있고, 확인 전 내용이에요).</p>}
        </div>
      )}
    </div>
  )
}

// 블록 조립 렌더: blocks를 seq 1, 2, 3... 순서대로 tool 묶음과 답 토막을 붙여서 보여 준다 (말풍선은 하나).
// 붙어 있는 tool 블록은 하나의 묶음으로 접어 보여 준다. 커서는 맨 끝 답 토막에만 붙인다.
// blocks가 없는 옛날 답은 아래 TraceSegments(문자 위치)로 보여 준다
function BlockSegments({ message, typing, working }) {
  const live = message.pending
  const cursor = (typing || live) && <span className="ml-0.5 inline-block h-4 w-0.5 translate-y-0.5 animate-pulse bg-emerald-500" />
  const ordered = [...(message.blocks ?? [])].sort((a, b) => (a.seq ?? 0) - (b.seq ?? 0))
  const items = []
  for (const b of ordered) {
    const last = items[items.length - 1]
    if (b.kind === 'tool' && last?.kind === 'tools') last.steps.push(b.step)
    else if (b.kind === 'tool') items.push({ kind: 'tools', steps: [b.step] })
    else if (b.kind === 'reasoning') items.push({ kind: 'reasoning', text: b.text, seconds: b.seconds })
    else items.push({ kind: 'answer', text: b.text })
  }
  const steps = (message.blocks ?? []).filter((b) => b.kind === 'tool').map((b) => b.step)
  return (
    <>
      {items.map((it, i) =>
        it.kind === 'tools' ? (
          <ToolGroup key={`g${i}`} group={{ steps: it.steps }} live={live} />
        ) : it.kind === 'reasoning' ? (
          <ReasoningBlock key={`r${i}`} text={it.text} seconds={it.seconds} thinking={live && i === items.length - 1} />
        ) : (
          <div key={`t${i}`}>
            <ReplyText text={it.text} cursor={i === items.length - 1 ? cursor : null} />
          </div>
        ),
      )}
      {live && (
        <TraceFooter
          steps={steps}
          status={working ? message.status : '답변 쓰는 중'}
          thought={message.liveThought}
          answering={message.answering || !working}
        />
      )}
    </>
  )
}

// 도구 묶음과 답 토막을 온 순서대로 번갈아 보여 준다 (말풍선은 하나).
// blocks가 없는 옛날 답 전용. 각 묶음의 at = 그 묶음을 부르기 시작할 때 와 있던 답 길이
function TraceSegments({ message, shown, typing, working }) {
  if ((message.blocks ?? []).length > 0) {
    return <BlockSegments message={message} typing={typing} working={working} />
  }
  const live = message.pending
  const groups = groupSteps(message.steps ?? [])
  const text = shown ?? ''
  const cursor = (typing || message.pending) && <span className="ml-0.5 inline-block h-4 w-0.5 translate-y-0.5 animate-pulse bg-emerald-500" />
  const out = []
  let pos = 0
  groups.forEach((group, i) => {
    const at = Math.min(group.at ?? 0, text.length)
    if (at > pos) {
      out.push(
        <div key={`t${i}`}>
          <ReplyText text={text.slice(pos, at)} />
        </div>,
      )
    }
    out.push(<ToolGroup key={`g${i}`} group={group} live={live} />)
    pos = Math.max(pos, at)
  })
  const rest = text.slice(pos)
  if (rest) {
    out.push(
      <div key="tlast">
        <ReplyText text={rest} cursor={cursor} />
      </div>,
    )
  }
  return (
    <>
      {out}
      {live && (
        <TraceFooter
          steps={message.steps ?? []}
          status={working ? message.status : '답변 쓰는 중'}
          thought={message.liveThought}
          answering={message.answering || !working}
        />
      )}
    </>
  )
}

function Suggestions({ items, onPick }) {
  return (
    <div className="mt-3 flex flex-wrap gap-1.5">
      {items.map((s) => (
        <button
          key={s.name}
          type="button"
          onClick={() => onPick(s)}
          className="rounded-full border border-emerald-300 bg-emerald-50 px-3 py-1 text-xs font-medium text-emerald-800 hover:bg-emerald-100"
        >
          💊 {s.name}
        </button>
      ))}
    </div>
  )
}

const PHOTO_IMG = 'max-h-48 rounded-2xl border border-slate-200 object-cover shadow-sm'

// 보낸 사진: 누르면 약 봉투 화면과 같은 크게 보기 창 (확대·축소·끌어 옮기기, 사용자 요청)
function ChatPhoto({ src }) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        aria-label="사진 크게 보기"
        title="눌러서 크게 보기"
        className="cursor-zoom-in rounded-2xl transition hover:opacity-90 focus:outline-none focus-visible:ring-2 focus-visible:ring-emerald-500"
      >
        <img src={src} alt="첨부한 사진" className={PHOTO_IMG} />
      </button>
      {open && <PhotoModal url={src} title="보낸 사진" alt="채팅에 보낸 사진" onClose={() => setOpen(false)} />}
    </>
  )
}
const PHOTO_MARK = 'rounded-2xl rounded-br-md border border-slate-200 bg-slate-50 px-3 py-1.5 text-xs text-slate-500'

// 대화에 남긴 사진 (다시 열었을 때). 받지 못하면(지운 사진·동의 철회) '사진' 표시만
// 받은 사진은 api/chat.js의 메모리 캐시가 기억해 대화를 오갈 때 다시 받지 않는다 (주소도 캐시가 지움)
function StoredPhoto({ messageId, conversationId }) {
  const [src, setSrc] = useState(null)
  const [missing, setMissing] = useState(false)
  useEffect(() => {
    let alive = true
    fetchChatPhoto(messageId, conversationId).then((got) => {
      if (!alive) return
      if (got) setSrc(got)
      else setMissing(true)
    })
    return () => {
      alive = false
    }
  }, [messageId, conversationId])
  if (missing) return <div className={PHOTO_MARK}>📷 사진 (지워졌어요)</div>
  if (!src) return <div className={PHOTO_MARK}>📷 사진 불러오는 중…</div>
  return <ChatPhoto src={src} />
}

export default function MessageBubble({ message, onSuggest, onAskPhoto, onAddedPhoto }) {
  const { shown, typing } = useTypewriter(message.content ?? '', Boolean(message.animate))

  if (message.role === 'user') {
    return (
      <div className="flex justify-end">
        <div className="flex max-w-[80%] flex-col items-end gap-1.5">
          {/* 방금 올린 사진은 이 화면의 미리보기, 다시 열면 서버에 남긴 줄인 사진 (예전 대화는 '사진' 표시만) */}
          {message.image && <ChatPhoto src={message.image} />}
          {!message.image && message.photoStored && <StoredPhoto messageId={message.id} conversationId={message.conversationId} />}
          {!message.image && message.photoSent && !message.photoStored && <div className={PHOTO_MARK}>📷 사진</div>}
          {message.content && (
            <div className="whitespace-pre-wrap rounded-3xl bg-bubble px-5 py-3 text-[15px] leading-7 text-slate-900">
              {message.content}
            </div>
          )}
        </div>
      </div>
    )
  }

  const working = message.pending && !message.content
  const finished = !message.pending && !typing
  const wide = message.placeMap ? 'w-full ' : '' // 지도는 글 길이와 상관없이 말풍선을 넓게 쓴다
  return (
    <div className="flex items-start">
      {/* AI 답은 바탕색 없이 옅은 테두리 상자 (사용자 말은 회색 말풍선). 응급·실패는 색 상자 */}
      <div
        className={`text-[15px] leading-7 ${wide}${
          message.emergency
            ? 'max-w-[92%] rounded-3xl border border-red-300 bg-red-50 px-5 py-4 text-red-900 sm:max-w-[85%]'
            : message.failed
              ? 'max-w-[92%] rounded-3xl border border-amber-200 bg-amber-50 px-5 py-4 text-amber-900 sm:max-w-[85%]'
              : 'max-w-[92%] rounded-3xl border border-slate-200 px-5 py-4 text-slate-900 sm:max-w-[85%]'
        }`}
      >
        {message.emergency && <p className="mb-1 text-xs font-semibold text-red-700">🚨 응급 안내</p>}
        {message.failed && <p className="mb-1 text-xs font-semibold text-amber-700">⚠️ 답변을 만들지 못했어요 — 다시 물어봐 주세요</p>}
        <TraceSegments message={message} shown={shown} typing={typing} working={working} />
        {/* 방금 받은 답만 바로 찾고, 다시 연 대화는 '지도 보기'를 눌러야 찾는다 (위치 권한을 다시 묻지 않게) */}
        {finished && message.placeMap && <PlaceMapCard place={message.placeMap.place} kinds={message.placeMap.kinds} autoStart={!!message.mapAutoStart} />}
        {finished && message.photo && <PhotoConfirm photo={message.photo} onAsk={onAskPhoto} onAdded={onAddedPhoto} />}
        {finished && message.links?.length > 0 && <PageLinks items={message.links} />}
        {finished && message.suggestions?.length > 0 && onSuggest && <Suggestions items={message.suggestions} onPick={onSuggest} />}
        {finished && <SourceList sources={message.sources} labelSources={message.labelSources} webSources={message.webSources} recordSources={message.recordSources} />}
      </div>
    </div>
  )
}
