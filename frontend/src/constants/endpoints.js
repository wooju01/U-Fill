// 백엔드 API 경로. 경로를 바꿀 때는 여기만 고친다.
export const ENDPOINTS = {
  health: '/health',
  auth: {
    signup: '/api/v1/auth/signup',
    login: '/api/v1/auth/login',
    me: '/api/v1/auth/me',
    logout: '/api/v1/auth/logout',
  },
  medications: '/api/v1/medications', // F01
  medicationsImport: '/api/v1/medications/import', // F01 심평원 엑셀 가져오기
  // 사람 약 상세 뒤에 붙는 병용금기 경로 (/api/v1/drugs/human/{id}/combo-taboos)
  comboTaboos: '/combo-taboos',
  drugs: {
    human: '/api/v1/drugs/human', // F02
    animal: '/api/v1/drugs/animal', // F03
    supplement: '/api/v1/supplements', // F04
  },
  ocrEnvelope: '/api/v1/ocr/envelope', // F05
  ocrEnvelopeStream: '/api/v1/ocr/envelope/stream', // F05 진행 상황을 한 줄씩 (NDJSON)
  search: '/api/v1/search', // F06
  chat: '/api/v1/chat', // F07
  chatStream: '/api/v1/chat/stream', // F07 (진행 상황 실시간)
  chatPhoto: '/api/v1/chat/photo', // F07 (사진에서 약 이름 찾기)
  chatWs: '/api/v1/chat/ws', // F07 WebSocket (질문·이어받기, 답은 서버가 끝까지 만들어 저장)
  chatConversations: '/api/v1/chat/conversations', // F07 내 대화 목록·내용·제목 바꾸기·지우기
  chatModels: '/api/v1/chat/models', // F07 고를 수 있는 채팅 모델
  searchStream: '/api/v1/search/stream', // F06 공공 API 결과를 오는 대로 (NDJSON)
  interactions: '/api/v1/interactions', // F08, F09
  foods: '/api/v1/foods', // F10
  schedule: '/api/v1/schedule', // F11
  summary: '/api/v1/summary', // F12
}
