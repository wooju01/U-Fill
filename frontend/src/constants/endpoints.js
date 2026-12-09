// 백엔드 API 경로. 경로를 바꿀 때는 여기만 고친다.
export const ENDPOINTS = {
  health: '/health',
  myMeds: '/api/v1/my-meds', // F01
  drugs: {
    human: '/api/v1/drugs/human', // F02
    animal: '/api/v1/drugs/animal', // F03
    supplement: '/api/v1/supplements', // F04
  },
  ocrEnvelope: '/api/v1/ocr/envelope', // F05
  search: '/api/v1/search', // F06
  chat: '/api/v1/chat', // F07
  chatStream: '/api/v1/chat/stream', // F07 (진행 상황 실시간)
  chatPhoto: '/api/v1/chat/photo', // F07 (사진에서 약 이름 찾기)
  searchStream: '/api/v1/search/stream', // F06 공공 API 결과를 오는 대로 (NDJSON)
  interactions: '/api/v1/interactions', // F08, F09
  foods: '/api/v1/foods', // F10
  schedule: '/api/v1/schedule', // F11
  summary: '/api/v1/summary', // F12
}
