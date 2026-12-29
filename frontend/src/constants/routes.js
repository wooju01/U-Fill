// 화면 경로와 메뉴. 경로를 바꿀 때는 여기만 고친다.
export const ROUTES = {
  home: '/',
  login: '/login',
  signup: '/signup',
  admin: '/admin',
  search: '/search',
  drugDetail: (kind, id) => `/drugs/${kind}/${id}`,
  medications: '/medications',
  envelope: '/envelope',
  pill: '/pill',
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
  { to: ROUTES.envelope, icon: 'doc', label: '약 봉투 사진', desc: '봉투를 찍으면 약 이름과 복용법을' },
  { to: ROUTES.pill, icon: 'pill', label: '알약 사진', desc: '각인·모양·색으로 무슨 약인지' },
  { to: ROUTES.pharmacies, icon: 'pin', label: '약국/병원 찾기', desc: '지금 문 연 곳을 지도에서' },
]

// 휴대폰 아래 탭 (components/common/BottomTabs). 사진 탭은 약 봉투·알약을 고르는 시트를 연다
export const MOBILE_TABS = [
  { to: ROUTES.search, label: '검색', icon: 'search', match: [ROUTES.search, '/drugs/'] },
  { to: ROUTES.chat, label: 'AI 채팅', icon: 'chat' },
  {
    label: '사진',
    icon: 'camera',
    match: [ROUTES.envelope, ROUTES.pill],
    children: [
      { to: ROUTES.envelope, label: '약 봉투', emoji: '📄', hint: '봉투·영수증 읽기' },
      { to: ROUTES.pill, label: '알약', emoji: '💊', hint: '각인·모양으로 찾기' },
    ],
  },
  { to: ROUTES.pharmacies, label: '약국', icon: 'pin' },
  { to: ROUTES.medications, label: '내 정보', icon: 'user' },
]
