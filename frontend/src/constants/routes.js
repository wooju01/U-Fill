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

// 헤더 메뉴와 홈 화면 카드가 같이 쓴다. 홈은 헤더의 U-Fill 글자로 간다.
// 조합 확인·하루 일정은 메뉴에서만 뺐고 화면(주소)은 남아 있다.
export const NAV_ITEMS = [
  { to: ROUTES.search, label: '약 검색', desc: '사람 약·동물용 약·건강기능식품 (F02~F04, F06)' },
  { to: ROUTES.chat, label: 'AI 채팅', desc: '약 정보를 근거로 묻고 답하기 (F07)' },
  { to: ROUTES.medications, label: '내 정보', desc: '복용 중인 약 등록·조회 (F01)' },
  { to: ROUTES.envelope, label: '약 봉투 사진', desc: '사진에서 약 이름 추출 (F05)' },
  { to: ROUTES.pill, label: '알약 사진', desc: '알약 사진으로 무슨 약인지 찾기 (식약처 낱알식별 정보)' },
  { to: ROUTES.pharmacies, label: '약국/병원 찾기', desc: '내 주변 약국·병원을 지도에서 찾기 (F13)' },
]
