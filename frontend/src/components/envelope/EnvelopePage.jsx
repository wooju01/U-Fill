import { useState } from 'react'
import { PageTitle } from '../common/Status.jsx'
import PhotoModal from '../common/PhotoModal.jsx'
import Icon from '../common/Icon.jsx'

// 약 봉투 사진 분석 화면의 모양 (채팅 창이 아닐 때, pages/EnvelopeUpload가 씀). 분석 상태·동작은 EnvelopeUpload가 넘겨준다.
// 왼쪽 카드: 사진 올리기(끌어다 놓기·클릭)·촬영 팁·분석 버튼 / 오른쪽 카드: 진행 상황·분석 결과 (결과 전에는 빈 미리보기).
// 서버는 사진을 10MB까지 받는다 (routers/_image.py). 분석하면 사진을 보기용으로 줄여 analysis_photos에 저장한다 (건강정보 동의 필요)

const TIPS = [
  ['빛 반사 피하기', '조명이 반사되지 않는 밝은 곳에서 찍어 주세요.'],
  ['글자 수평 맞추기', '글자가 수평이 되도록 정면에서 찍어 주세요.'],
  ['개인정보 가리기', '이름·주소 같은 개인정보는 가리고 찍어도 괜찮아요.'],
]

const isImage = (f) => f && (f.type.startsWith('image/') || /\.(heic|heif)$/i.test(f.name))

function Card({ icon, title, side, children }) {
  return (
    <section className="min-w-0 space-y-4 rounded-2xl border border-slate-200 bg-panel p-5 shadow-sm">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="flex items-center gap-2 text-base font-semibold text-slate-900">
          <span className="text-emerald-600">{icon}</span>
          {title}
        </h2>
        {side}
      </div>
      {children}
    </section>
  )
}

// 결과 전 빈 미리보기: 어떤 내용이 나올지 칸 이름과 회색 줄로만 보여 준다 (예시 약 이름은 넣지 않음)
function EmptyPreview({ waiting }) {
  const bars = (
    <div className="mt-2 space-y-1.5">
      <div className="h-2 w-11/12 rounded-full bg-slate-200" />
      <div className="h-2 w-7/12 rounded-full bg-slate-200" />
    </div>
  )
  return (
    <div className="space-y-3">
      <div className="flex flex-col items-center gap-3 py-4 text-center">
        <div className="flex h-24 w-24 items-center justify-center rounded-full bg-emerald-50 text-emerald-600">
          <Icon name="doc" className="h-10 w-10" />
        </div>
        <p className="font-medium text-slate-800">사진을 올리고 분석하면 결과가 여기에 보여요</p>
      </div>
      <div className="rounded-xl border border-slate-200 p-4">
        <p className="flex items-center gap-2 text-sm font-medium text-slate-700">
          <Icon name="pill" className="h-4 w-4 text-emerald-600" /> 약 이름
        </p>
        {bars}
      </div>
      <div className="rounded-xl border border-slate-200 p-4">
        <p className="text-sm font-medium text-slate-700">🕒 복용 방법 <span className="font-normal text-slate-500">(1회 양 · 하루 횟수 · 일수 · 복용 시간)</span></p>
        {bars}
      </div>
      <p className="rounded-xl bg-bubble py-2.5 text-center text-sm text-slate-500">
        {waiting ? "'분석 시작하기'를 눌러 주세요" : '대기 중'}
      </p>
    </div>
  )
}

export default function EnvelopePage({
  embedded, state, file, prep, fileField, prepNote, statusBody, resultBody, dialog,
  onPickClick, onDropFile, onAnalyze, onCancel, onRestart,
}) {
  const [over, setOver] = useState(false)
  const [zoom, setZoom] = useState(false)
  const url = state.photoUrl
  const locked = state.loading

  function drop(e) {
    e.preventDefault()
    setOver(false)
    if (locked) return
    const f = e.dataTransfer.files?.[0]
    if (isImage(f)) onDropFile(f)
  }

  return (
    <div className="space-y-4">
      {dialog}
      {!embedded && <PageTitle>약 봉투 사진 분석</PageTitle>}
      <div className="grid items-start gap-6 lg:grid-cols-2">
        <Card
          icon={<Icon name="camera" className="h-5 w-5" />}
          title="약 봉투 사진 업로드"
          side={<span className="rounded-full border border-slate-200 px-2.5 py-0.5 text-xs text-slate-500">🔒 분석한 사진은 줄여서 내 계정에만 저장해요</span>}
        >
          {fileField}
          {url ? (
            // 고른(분석한) 사진. 누르면 크게 본다
            <div className="space-y-2 rounded-2xl border border-slate-200 p-3">
              <button type="button" onClick={() => setZoom(true)} title="크게 보기" className="block w-full cursor-zoom-in">
                <img src={url} alt="고른 약 봉투 사진" className="max-h-80 w-full rounded-lg object-contain" />
              </button>
              <div className="flex items-center justify-between gap-2 text-xs text-slate-500">
                <span className="truncate">{file ? file.name : '분석한 사진'} · 누르면 크게 볼 수 있어요</span>
              </div>
              {zoom && <PhotoModal url={url} onClose={() => setZoom(false)} />}
            </div>
          ) : (
            <div
              role="button"
              tabIndex={locked ? -1 : 0}
              onClick={() => !locked && onPickClick()}
              onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && !locked && onPickClick()}
              onDragOver={(e) => { e.preventDefault(); if (!locked) setOver(true) }}
              onDragLeave={() => setOver(false)}
              onDrop={drop}
              className={`flex cursor-pointer flex-col items-center gap-2 rounded-2xl border-2 border-dashed px-4 py-10 text-center transition-colors ${
                over ? 'border-emerald-500 bg-emerald-50' : 'border-emerald-300 hover:bg-emerald-50/50'
              }`}
            >
              <Icon name="doc" className="h-10 w-10 text-emerald-600" />
              <p className="font-medium text-slate-800">사진을 여기에 끌어다 놓거나 눌러서 올려 주세요</p>
              <p className="text-xs text-slate-500">JPG · PNG · HEIC(아이폰), 최대 10MB</p>
              <span className="mt-2 rounded-lg bg-emerald-600 px-4 py-2 text-sm font-medium text-white">사진 선택하기</span>
              {state.data && <p className="mt-1 text-xs text-slate-500">분석한 사진은 새로고침하면 사라져요.</p>}
            </div>
          )}
          {prepNote}

          <div className="space-y-2 rounded-2xl border border-emerald-100 bg-emerald-50/60 p-4">
            <p className="text-sm font-semibold text-slate-800">💡 촬영 팁</p>
            <ul className="space-y-1.5">
              {TIPS.map(([head, body]) => (
                <li key={head} className="flex gap-2 text-sm">
                  <span className="text-emerald-600">✓</span>
                  <span>
                    <span className="font-medium text-slate-800">{head}</span>
                    <span className="block text-xs text-slate-500">{body}</span>
                  </span>
                </li>
              ))}
            </ul>
          </div>

          {locked ? (
            <button type="button" onClick={onCancel}
              className="w-full rounded-xl border border-slate-300 bg-panel py-3 text-sm font-medium text-slate-700 hover:bg-bubble">
              분석 취소
            </button>
          ) : (
            <div className="flex gap-2">
              <button type="button" onClick={() => onAnalyze()} disabled={!file || prep.busy}
                className="flex-1 rounded-xl bg-emerald-600 py-3 text-sm font-semibold text-white hover:bg-emerald-700 disabled:opacity-50">
                ✨ 분석 시작하기
              </button>
              {/* '새로 분석하기' = 옛 '다른 사진 고르기' + 처음으로 (사용자 요청): 결과가 있으면 확인 뒤 지우고 사진 고르기 창을 연다 */}
              {(state.data || url) && (
                <button type="button" onClick={onRestart}
                  className="rounded-xl border border-slate-300 bg-panel px-4 py-3 text-sm font-medium text-slate-700 hover:bg-bubble">
                  새로 분석하기
                </button>
              )}
            </div>
          )}
        </Card>

        <Card icon={<span aria-hidden>📋</span>} title="분석 결과">
          {statusBody}
          {resultBody ? <div className="space-y-3">{resultBody}</div> : !locked && <EmptyPreview waiting={Boolean(file)} />}
        </Card>
      </div>
      <p className="text-center text-xs text-slate-400">분석 결과는 참고용이에요. 정확한 처방 정보는 약 봉투와 처방전을 꼭 확인해 주세요.</p>
    </div>
  )
}
