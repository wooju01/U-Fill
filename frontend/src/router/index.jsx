import { Route, Routes } from 'react-router-dom'
import MainLayout from '../layouts/MainLayout.jsx'
import RequireAuth from './RequireAuth.jsx'
import Home from '../pages/Home.jsx'
import Login from '../pages/Login.jsx'
import Signup from '../pages/Signup.jsx'
import Admin from '../pages/Admin.jsx'
import Search from '../pages/Search.jsx'
import DrugDetail from '../pages/DrugDetail.jsx'
import Medications from '../pages/Medications.jsx'
import EnvelopeUpload from '../pages/EnvelopeUpload.jsx'
import PillPhoto from '../pages/PillPhoto.jsx'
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
          <Route path="envelope" element={<EnvelopeUpload />} />
          <Route path="pill" element={<PillPhoto />} />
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
