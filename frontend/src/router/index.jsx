import { Navigate, Route, Routes } from 'react-router-dom'
import { ROUTES } from '../constants/routes.js'
import MainLayout from '../layouts/MainLayout.jsx'
import RequireAuth from './RequireAuth.jsx'
import Home from '../pages/Home.jsx'
import Login from '../pages/Login.jsx'
import Signup from '../pages/Signup.jsx'
import Admin from '../pages/Admin.jsx'
import Search from '../pages/Search.jsx'
import DrugDetail from '../pages/DrugDetail.jsx'
import Medications from '../pages/Medications.jsx'
import PhotoSearch from '../pages/PhotoSearch.jsx'
import Interactions from '../pages/Interactions.jsx'
import Schedule from '../pages/Schedule.jsx'
import Chat from '../pages/Chat.jsx'
import Pharmacies from '../pages/Pharmacies.jsx'

// 화면 라우팅. 경로 문자열은 constants/routes.js와 맞춘다.
// login·signup을 뺀 모든 화면은 로그인이 필요하다.
export default function AppRouter() {
  return (
    <Routes>
      <Route element={<MainLayout />}>
        <Route path="login" element={<Login />} />
        <Route path="signup" element={<Signup />} />
        <Route element={<RequireAuth />}>
          <Route index element={<Home />} />
          <Route path="search" element={<Search />} />
          <Route path="drugs/:kind/:id" element={<DrugDetail />} />
          <Route path="medications" element={<Medications />} />
          <Route path="photo" element={<PhotoSearch />} />
          {/* 예전 주소: 알약·약봉투 검색으로 넘기고 그 쪽 버튼을 골라 둔다 */}
          <Route path="envelope" element={<Navigate to={ROUTES.photo} replace />} />
          <Route path="pill" element={<Navigate to={`${ROUTES.photo}?kind=pill`} replace />} />
          <Route path="interactions" element={<Interactions />} />
          <Route path="schedule" element={<Schedule />} />
          <Route path="chat" element={<Chat />} />
          <Route path="pharmacies" element={<Pharmacies />} />
          <Route path="admin" element={<Admin />} />
        </Route>
      </Route>
    </Routes>
  )
}
