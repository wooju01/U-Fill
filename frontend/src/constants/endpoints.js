// 백엔드 API 경로. 경로를 바꿀 때는 여기만 고친다.
const MEDICATIONS_BASE = '/api/v1/medications' // F01
export const ENDPOINTS = {
  health: '/health',
  auth: {
    signup: '/api/v1/auth/signup',
    login: '/api/v1/auth/login',
    me: '/api/v1/auth/me',
    logout: '/api/v1/auth/logout',
  },
  admin: {
    users: '/api/v1/admin/users', // 가입 신청 목록 (?status=pending|approved|rejected)
    approve: (id) => `/api/v1/admin/users/${id}/approve`, // 대기 → 승인
    reject: (id) => `/api/v1/admin/users/${id}/reject`, // 대기 → 거절
  },
  medications: MEDICATIONS_BASE, // F01
  medicationsCurrent: `${MEDICATIONS_BASE}/current`, // F01 오늘 먹는 약만 (약 검색의 조합확인 목록)
  medicationsCautions: `${MEDICATIONS_BASE}/cautions`, // F01 복용 주의 (최근 한 달: 하루 용량·기간·마약류·같은 성분)
  medicationsCautionCombinations: `${MEDICATIONS_BASE}/cautions/combinations`, // F01 복용 주의 (병용금기·효능군, 오래 걸림)
  medicationOne: (id) => `${MEDICATIONS_BASE}/${id}`, // F01 한 건 수정·삭제
  medicationByDate: (date) => `${MEDICATIONS_BASE}/by-date/${date}`, // F01 일자 단위 삭제
  medicationsVisits: '/api/v1/medications/visits', // F01 진찰 기록
  medicationVisitOne: (id) => `/api/v1/medications/visits/${id}`, // F01 진찰 한 건 수정·삭제
  medicationsDateMemos: '/api/v1/medications/date-memos', // F01 일자별 메모
  dateMemoOne: (date) => `${MEDICATIONS_BASE}/date-memos/${date}`, // F01 일자별 메모 쓰기
  medicationsImport: '/api/v1/medications/import', // F01 심평원 엑셀 가져오기
  // 사람 약 상세 뒤에 붙는 병용금기 경로 (/api/v1/drugs/human/{id}/combo-taboos)
  comboTaboos: '/combo-taboos',
  medicationsImportPdf: '/api/v1/medications/import-pdf', // F01 심평원 내 진료정보 열람(PDF) 가져오기
  consent: (key) => `/api/v1/consents/${key}`, // 민감정보 동의서 보기·동의하기 (PDF 가져오기·약 봉투 사진)
  drugHumanIds: '/api/v1/drugs/human/ids', // F02 약 이름 → 약 번호 (약 봉투 화면에서 상세 화면 열기)
  drugHumanResolve: '/api/v1/drugs/human/resolve', // F02 약 이름 하나 → 약 번호, 없으면 공공 API에서 찾아 저장 (내 정보 화면)
  drugs: {
    human: '/api/v1/drugs/human', // F02
    animal: '/api/v1/drugs/animal', // F03
    supplement: '/api/v1/supplements', // F04
  },
  ocrEnvelope: '/api/v1/ocr/envelope', // F05
  ocrEnvelopeStream: '/api/v1/ocr/envelope/stream', // F05 진행 상황을 한 줄씩 (NDJSON)
  ocrEnvelopeCheckName: '/api/v1/ocr/envelope/check-name', // F05 직접 고친 약 이름 다시 찾기
  // 알약 사진으로 약 찾기: ① 겉모습(Qwen3.5-4B) → ② 각인(같은 Qwen3.5-4B) → ③ 약 찾기(AI 없음, 각인을 고치면 이것만 다시)
  pillLook: '/api/v1/pills/look',
  pillImprint: '/api/v1/pills/imprint',
  pillCandidates: '/api/v1/pills/candidates',
  search: '/api/v1/search', // F06
  chat: '/api/v1/chat', // F07
  chatStream: '/api/v1/chat/stream', // F07 (진행 상황 실시간)
  chatPhoto: '/api/v1/chat/photo', // F07 (사진에서 약 이름 찾기, 확인 카드는 대화 기록에 남김)
  chatEnvelopeRecord: '/api/v1/chat/envelope-record', // F07 약 봉투 모달에서 끝난 분석 결과(찾은 약 목록)와 사진을 대화에 남기기
  chatPhotoCard: (id) => `/api/v1/chat/photo-cards/${id}`, // F07 사진 카드에서 질문함·내 정보에 추가함 남기기
  chatPhotoImage: (messageId) => `/api/v1/chat/photos/${messageId}`, // F07 대화에 남긴 사진 (보기용으로 줄인 것, 내 것만)
  chatWs: '/api/v1/chat/ws', // F07 WebSocket (질문·이어받기, 답은 서버가 끝까지 만들어 저장)
  chatConversations: '/api/v1/chat/conversations', // F07 내 대화 목록·내용·제목 바꾸기·지우기
  chatModels: '/api/v1/chat/models', // F07 고를 수 있는 채팅 모델
  searchStream: '/api/v1/search/stream', // F06 공공 API 결과를 오는 대로 (NDJSON)
  interactions: '/api/v1/interactions', // F08, F09
  foods: '/api/v1/foods', // F10
  schedule: '/api/v1/schedule', // F11
  summary: '/api/v1/summary', // F12
  pharmaciesNearby: '/api/v1/pharmacies/nearby', // F13 가까운 약국
  pharmacyOne: (id) => `/api/v1/pharmacies/${id}`, // F13 약국 한 곳의 요일별 운영 시간
  hospitalsNearby: '/api/v1/hospitals/nearby', // F13 가까운 병원
  hospitalOne: (id) => `/api/v1/hospitals/${id}`, // F13 병원 한 곳의 진료과목·요일별 진료 시간
}
