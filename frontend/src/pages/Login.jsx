import { useState } from 'react'
import { Link, Navigate, useNavigate, useSearchParams } from 'react-router-dom'
import { getToken, login } from '../api'
import { ROUTES } from '../constants/routes.js'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import { buttonClass, inputClass } from '../styles/classes.js'

// 로그인 후 돌아갈 화면. 외부 주소로의 이동은 막는다.
export function safeNext(value) {
  return value && value.startsWith('/') ? value : ROUTES.medications
}

export default function Login() {
  const navigate = useNavigate()
  const [params] = useSearchParams()
  const next = safeNext(params.get('next'))
  const [form, setForm] = useState({ login_id: '', password: '' })
  const [error, setError] = useState(null)

  // 이미 로그인했으면 폼 대신 원래 화면으로 돌려보낸다
  if (getToken()) return <Navigate to={next} replace />

  async function submit(e) {
    e.preventDefault()
    setError(null)
    try {
      await login(form)
      navigate(next)
    } catch (err) {
      setError(err)
    }
  }

  return (
    <div className="mx-auto max-w-sm space-y-4">
      <PageTitle>로그인</PageTitle>
      <form onSubmit={submit} className="space-y-3 rounded-lg border border-slate-200 bg-white p-4">
        <input className={`${inputClass} w-full`} placeholder="아이디" value={form.login_id}
          onChange={(e) => setForm({ ...form, login_id: e.target.value })} required minLength={3} />
        <input className={`${inputClass} w-full`} type="password" placeholder="비밀번호" value={form.password}
          onChange={(e) => setForm({ ...form, password: e.target.value })} required />
        <ErrorMessage error={error} />
        <button className={`${buttonClass} w-full`}>로그인</button>
      </form>
      <p className="text-center text-sm text-slate-500">
        아직 계정이 없나요? <Link to={ROUTES.signup} className="text-emerald-700 underline">회원가입</Link>
      </p>
    </div>
  )
}
