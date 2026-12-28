import { useEffect, useState } from 'react'
import { Navigate, Outlet, useLocation } from 'react-router-dom'
import { fetchMe, getToken } from '../api'
import { ROUTES } from '../constants/routes.js'
import { Loading } from '../components/common/Status.jsx'

// 로그인한 사용자만 안쪽 화면을 보여준다. 토큰이 없거나 깨졌으면 로그인으로 보낸다.
export default function RequireAuth() {
  const location = useLocation()
  const [state, setState] = useState('checking') // checking | ok | deny

  useEffect(() => {
    if (!getToken()) {
      setState('deny')
      return
    }
    // 이미 확인된 뒤 화면을 옮길 때는 '확인 중'으로 바꾸지 않고 뒤에서 다시 확인한다.
    // 바꾸면 화면이 한 번 사라졌다 다시 그려져, 옮겨 온 화면이 처음에 한 일(홈에서 넘긴 채팅 질문 등)이 날아간다
    setState((prev) => (prev === 'ok' ? 'ok' : 'checking'))
    fetchMe()
      .then(() => setState('ok'))
      .catch(() => setState('deny'))
  }, [location.pathname])

  if (state === 'checking') return <Loading />
  if (state === 'deny') {
    const next = encodeURIComponent(location.pathname + location.search)
    return <Navigate to={`${ROUTES.login}?next=${next}`} replace />
  }
  return <Outlet />
}
