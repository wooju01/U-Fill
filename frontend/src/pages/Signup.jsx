import { useState } from 'react'
import { Link, Navigate, useSearchParams } from 'react-router-dom'
import { getToken, signup } from '../api'
import { ROUTES } from '../constants/routes.js'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import { buttonClass, inputClass } from '../styles/classes.js'
import { safeNext } from './Login.jsx'

// 입력값 오류(422)는 백엔드 문구 대신 이해하기 쉬운 안내를 보여준다
function toDisplayError(err) {
  if (err.status === 422) {
    return { message: '입력값을 확인하세요. 흔한 비밀번호는 쓸 수 없습니다.', code: err.code }
  }
  return err
}

export default function Signup() {
  const [params] = useSearchParams()
  const next = safeNext(params.get('next'))
  const [form, setForm] = useState({ login_id: '', password: '', nickname: '' })
  const [error, setError] = useState(null)
  // 가입 신청이 접수되면 자동 로그인 대신 승인 대기 안내를 보여준다 (승인 전 로그인은 403).
  const [done, setDone] = useState(null)

  // 이미 로그인했으면 폼 대신 원래 화면으로 돌려보낸다
  if (getToken()) return <Navigate to={next} replace />

  async function submit(e) {
    e.preventDefault()
    setError(null)
    try {
      const body = await signup({ login_id: form.login_id, password: form.password, nickname: form.nickname || null })
      setDone(body.message || '신청을 접수했습니다.')
    } catch (err) {
      setError(toDisplayError(err))
    }
  }

  if (done) {
    return (
      <div className="mx-auto max-w-sm space-y-4">
        <PageTitle>회원가입</PageTitle>
        <div className="rounded-lg border border-slate-200 bg-white p-4 text-sm text-slate-700">
          <p>{done}</p>
          <p className="mt-2">같은 아이디로 다시 신청해도 접수된 것으로만 보입니다.</p>
        </div>
        <p className="text-center text-sm text-slate-500">
          <Link to={ROUTES.login} className="text-emerald-700 underline">로그인하러 가기</Link>
        </p>
      </div>
    )
  }

  return (
    <div className="mx-auto max-w-sm space-y-4">
      <PageTitle>회원가입</PageTitle>
      <form onSubmit={submit} className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
        <input className={`${inputClass} w-full`} placeholder="아이디 (3자 이상)" value={form.login_id}
          onChange={(e) => setForm({ ...form, login_id: e.target.value })} required minLength={3} maxLength={50} />
        <input className={`${inputClass} w-full`} type="password" placeholder="비밀번호 (8자 이상)" value={form.password}
          onChange={(e) => setForm({ ...form, password: e.target.value })} required minLength={8} maxLength={100} />
        <input className={`${inputClass} w-full`} placeholder="별명 (선택)" value={form.nickname}
          onChange={(e) => setForm({ ...form, nickname: e.target.value })} maxLength={50} />
        <ErrorMessage error={error} />
        <button className={`${buttonClass} w-full`}>가입하고 로그인</button>
      </form>
      <p className="text-center text-sm text-slate-500">
        이미 계정이 있나요? <Link to={ROUTES.login} className="text-emerald-700 underline">로그인</Link>
      </p>
    </div>
  )
}
