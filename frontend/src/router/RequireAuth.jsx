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
    setState('checking')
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
