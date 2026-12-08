import { Route, Routes } from 'react-router-dom'
import MainLayout from '../layouts/MainLayout.jsx'
import Home from '../pages/Home.jsx'
import Search from '../pages/Search.jsx'
import DrugDetail from '../pages/DrugDetail.jsx'
import MyMeds from '../pages/MyMeds.jsx'
import EnvelopeUpload from '../pages/EnvelopeUpload.jsx'
import Interactions from '../pages/Interactions.jsx'
import Schedule from '../pages/Schedule.jsx'
import Chat from '../pages/Chat.jsx'

// 화면 라우팅. 경로 문자열은 constants/routes.js와 맞춘다.
export default function AppRouter() {
  return (
    <Routes>
      <Route element={<MainLayout />}>
        <Route index element={<Home />} />
        <Route path="search" element={<Search />} />
        <Route path="drugs/:kind/:id" element={<DrugDetail />} />
        <Route path="my-meds" element={<MyMeds />} />
        <Route path="envelope" element={<EnvelopeUpload />} />
        <Route path="interactions" element={<Interactions />} />
        <Route path="schedule" element={<Schedule />} />
        <Route path="chat" element={<Chat />} />
      </Route>
    </Routes>
  )
}
