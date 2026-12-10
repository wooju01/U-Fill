// 답할 AI 모델 고르기. 팀이 시험해 프롬프트를 등록한 모델만 나온다 (서버 GET /chat/models).
// llama 서버 설정에 없는 모델은 고를 수 없게 흐리게 보인다.
export default function ModelPicker({ models, value, onChange, disabled }) {
  if (models.length < 2) return null // 고를 게 없으면 숨긴다
  return (
    <label className="flex items-center gap-1.5 text-xs text-slate-500">
      <span className="hidden sm:inline">AI 모델</span>
      <select
        value={value ?? ''}
        onChange={(e) => onChange(e.target.value)}
        disabled={disabled}
        title="답할 AI 모델 (바꾸면 다음 질문부터 적용돼요. 처음 쓰는 모델은 올리느라 첫 답이 조금 늦어요)"
        className="rounded-full border border-slate-200 bg-white px-2.5 py-1 text-xs text-slate-700 outline-none hover:bg-slate-50 focus:border-emerald-400 disabled:opacity-50"
      >
        {models.map((m) => (
          <option key={m.id} value={m.id} disabled={!m.available}>
            {m.label}
            {m.available ? '' : ' (설치 안 됨)'}
          </option>
        ))}
      </select>
    </label>
  )
}
