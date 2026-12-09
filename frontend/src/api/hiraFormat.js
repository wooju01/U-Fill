// 심평원 엑셀 가져오기용 가벼운 정의. 무거운 복호화·파싱 라이브러리는 워커에서만 쓴다.

// 11컬럼 정의 (순서 = 해시 입력 순서와 같다)
export const FIELDS = [
  { key: 'dispense_date', label: '조제일자', keywords: ['조제일'] },
  { key: 'prescriber', label: '처방기관', keywords: ['처방기관'] },
  { key: 'dispenser', label: '조제기관', keywords: ['조제기관'] },
  { key: 'product_name', label: '제품명', keywords: ['제품명', '약품명'] },
  { key: 'efficacy_class', label: '약효분류', keywords: ['약효', '효능군', '효능분류'] },
  { key: 'ingredient_text', label: '성분명', keywords: ['성분'] },
  { key: 'item_code', label: '약품코드', keywords: ['약품코드', '품목코드', '품목기준'] },
  { key: 'unit', label: '단위', keywords: ['단위'] },
  { key: 'dose_once', label: '1회 투약량', keywords: ['1회', '회투약'] },
  { key: 'doses_daily', label: '1일 투여횟수', keywords: ['투여횟수', '횟수'] },
  { key: 'days_total', label: '총 투약일수', keywords: ['투약일수', '투여일수', '총일수'] },
]

// 한 번에 가져올 수 있는 최대 행 수
export const MAX_ROWS = 500

// 브라우저 메모리 보호용 파일 크기 상한 (20MB)
export const MAX_FILE_BYTES = 20 * 1024 * 1024

const BIRTHDATE_RE = /^\d{8}$/

export function assertBirthdate(v) {
  if (!BIRTHDATE_RE.test((v || '').trim())) throw new Error('생년월일 8자리 숫자를 입력하세요.')
}

// 편집 그리드용 빈 행
export function emptyRow() {
  return Object.fromEntries(FIELDS.map((f) => [f.key, '']))
}
