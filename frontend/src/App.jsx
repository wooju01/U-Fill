import { Route, Routes } from 'react-router-dom'
import Layout from './components/Layout.jsx'
import Home from './pages/Home.jsx'
import Search from './pages/Search.jsx'
import DrugDetail from './pages/DrugDetail.jsx'
import MyMeds from './pages/MyMeds.jsx'
import EnvelopeUpload from './pages/EnvelopeUpload.jsx'
import Interactions from './pages/Interactions.jsx'
import Schedule from './pages/Schedule.jsx'

// 화면 목록 (기능 번호는 README의 F01~F12 표 참고)
export default function App() {
  return (
    <Routes>
      <Route element={<Layout />}>
        <Route index element={<Home />} />
        <Route path="search" element={<Search />} />
        <Route path="drugs/:kind/:id" element={<DrugDetail />} />
        <Route path="my-meds" element={<MyMeds />} />
        <Route path="envelope" element={<EnvelopeUpload />} />
        <Route path="interactions" element={<Interactions />} />
        <Route path="schedule" element={<Schedule />} />
      </Route>
    </Routes>
  )
}
