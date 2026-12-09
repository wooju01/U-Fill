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
  drugs: {
    human: '/api/v1/drugs/human', // F02
    animal: '/api/v1/drugs/animal', // F03
    supplement: '/api/v1/supplements', // F04
  },
  ocrEnvelope: '/api/v1/ocr/envelope', // F05
  search: '/api/v1/search', // F06
  interactions: '/api/v1/interactions', // F08, F09
  foods: '/api/v1/foods', // F10
  schedule: '/api/v1/schedule', // F11
  summary: '/api/v1/summary', // F12
}
