// 화면 경로와 메뉴. 경로를 바꿀 때는 여기만 고친다.
export const ROUTES = {
  home: '/',
  login: '/login',
  signup: '/signup',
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

// 메뉴. 홈은 맨 위 'U-Fill'을 누르면 간다. 조합 확인·하루 일정은 메뉴에서 뺐고 경로는 남김(약 검색의 조합확인 목록이 대신함)
export const NAV_ITEMS = [
  { to: ROUTES.search, label: '약 검색', desc: '사람 약·동물용 약·건강기능식품 (F02~F04, F06)' },
  { to: ROUTES.chat, label: 'AI 채팅', desc: '약 정보를 근거로 묻고 답하기 (F07)' },
  { to: ROUTES.medications, label: '내 정보', desc: '복용 중인 약 등록·조회 (F01)' },
  { to: ROUTES.envelope, label: '약 봉투 사진', desc: '사진에서 약 이름 추출 (F05)' },
  { to: ROUTES.pill, label: '알약 사진', desc: '알약 사진으로 무슨 약인지 찾기 (식약처 낱알식별 정보)' },
  { to: ROUTES.pharmacies, label: '약국/병원 찾기', desc: '내 주변 약국·병원을 지도에서 찾기 (F13)' },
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
