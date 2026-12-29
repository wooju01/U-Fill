// 화면 경로와 메뉴. 경로를 바꿀 때는 여기만 고친다.
export const ROUTES = {
  home: '/',
  login: '/login',
  signup: '/signup',
  admin: '/admin',
  search: '/search',
  drugDetail: (kind, id) => `/drugs/${kind}/${id}`,
  medications: '/medications',
  photo: '/photo', // 알약·약봉투 검색 (?kind=pill이면 알약)
  envelope: '/envelope', // 예전 주소 → photo로 넘김
  pill: '/pill', // 예전 주소 → photo?kind=pill로 넘김
  interactions: '/interactions',
  schedule: '/schedule',
  chat: '/chat',
  pharmacies: '/pharmacies',
}

// 메뉴 (icon은 components/common/Icon의 이름 — 넓은 화면 왼쪽 아이콘 줄). 홈은 맨 위 'U-Fill'을 누르면 간다. 조합 확인·하루 일정은 메뉴에서 뺐고 경로는 남김(약 검색의 조합확인 목록이 대신함)
export const NAV_ITEMS = [
  { to: ROUTES.search, icon: 'search', label: '약 검색', desc: '사람 약·동물용 약을 이름이나 증상으로' },
  { to: ROUTES.chat, icon: 'chat', label: 'AI 채팅', desc: '식약처 설명서를 근거로 물어보기' },
  { to: ROUTES.medications, icon: 'user', label: '내 정보', desc: '먹는 약과 진료 기록을 한곳에' },
  { to: ROUTES.photo, icon: 'camera', label: '알약·약봉투 검색', desc: '봉투는 약 이름·복용법을, 알약은 무슨 약인지' },
  { to: ROUTES.pharmacies, icon: 'pin', label: '약국/병원 찾기', desc: '지금 문 연 곳을 지도에서' },
]

// 휴대폰 아래 탭 (components/common/BottomTabs). 사진 탭은 알약·약봉투 검색 화면으로 바로 간다
export const MOBILE_TABS = [
  { to: ROUTES.search, label: '검색', icon: 'search', match: [ROUTES.search, '/drugs/'] },
  { to: ROUTES.chat, label: 'AI 채팅', icon: 'chat' },
  { to: ROUTES.photo, label: '사진', icon: 'camera' },
  { to: ROUTES.pharmacies, label: '약국', icon: 'pin' },
  { to: ROUTES.medications, label: '내 정보', icon: 'user' },
]
