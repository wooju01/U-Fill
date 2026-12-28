import { useCallback, useEffect, useState } from 'react'
import { approveSignup, listSignupRequests, rejectSignup } from '../api/admin.js'
import { ErrorMessage, PageTitle } from '../components/common/Status.jsx'
import { buttonClass } from '../styles/classes.js'

// 최소 관리자 화면: 가입 신청(대기) 목록을 보고 승인·거절한다.
// 관리자만 들어올 수 있고, 아니면 권한 없음 안내가 나온다.
export default function Admin() {
  const [users, setUsers] = useState(null)
  const [error, setError] = useState(null)
  const [busy, setBusy] = useState(null)

  const load = useCallback(async () => {
    setError(null)
    try {
      const body = await listSignupRequests('pending')
      setUsers(body.users ?? [])
    } catch (err) {
      setError(err.status === 403
        ? { message: '관리자만 볼 수 있는 화면입니다.', code: err.code }
        : err)
      setUsers([])
    }
  }, [])

  useEffect(() => { load() }, [load])

  async function decide(id, fn) {
    setBusy(id)
    setError(null)
    try {
      await fn(id)
      await load()
    } catch (err) {
      setError(err)
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="mx-auto max-w-2xl space-y-4">
      <PageTitle>가입 승인</PageTitle>
      <ErrorMessage error={error} />
      {users === null ? (
        <p className="text-sm text-slate-500">불러오는 중…</p>
      ) : users.length === 0 ? (
        <p className="text-sm text-slate-500">대기 중인 신청이 없습니다.</p>
      ) : (
        <ul className="space-y-2">
          {users.map((u) => (
            <li key={u.id} className="flex items-center gap-3 rounded-lg border border-slate-200 bg-white p-3">
              <span className="min-w-0 flex-1">
                <span className="block truncate font-medium">{u.login_id}</span>
                <span className="block text-xs text-slate-500">
                  #{u.id}{u.nickname ? ` · ${u.nickname}` : ''}
                </span>
              </span>
              <button className={buttonClass} disabled={busy === u.id}
                onClick={() => decide(u.id, approveSignup)}>승인</button>
              <button className={`${buttonClass} opacity-80`} disabled={busy === u.id}
                onClick={() => decide(u.id, rejectSignup)}>거절</button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
