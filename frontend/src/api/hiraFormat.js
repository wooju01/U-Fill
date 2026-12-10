// 심평원 가져오기용 가벼운 정의. 무거운 복호화·파싱 라이브러리는 워커에서만 쓴다.
// 엑셀('내가 먹는 약 한눈에') + PDF(내 진료정보 열람) 두 양식을 둔다.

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

// ---- 심평원 내 진료정보 열람(PDF) ----

// 처방조제정보 표 8컬럼 (순번 제외). 서버 MedicationImportPdfRow와 키가 같다.
export const DOSE_PDF_FIELDS = [
  { key: 'dispense_date', label: '진료시작일' },
  { key: 'institution', label: '병·의원&약국' },
  { key: 'origin', label: '처방/조제' },
  { key: 'product_name', label: '약품명' },
  { key: 'ingredient_text', label: '성분명' },
  { key: 'dose_once', label: '1회 투약량' },
  { key: 'doses_daily', label: '1일 투여횟수' },
  { key: 'days_total', label: '총 투약일수' },
]

// 기본진료정보 표 10컬럼 (순번 제외). 서버 CareVisitImportRow와 키가 같다.
export const VISIT_PDF_FIELDS = [
  { key: 'visit_date', label: '진료시작일' },
  { key: 'institution', label: '병·의원&약국' },
  { key: 'department', label: '진단과' },
  { key: 'visit_type', label: '입원/외래' },
  { key: 'disease_code', label: '주상병코드' },
  { key: 'disease_name', label: '주상병명' },
  { key: 'visit_days', label: '내원일수' },
  { key: 'total_cost', label: '총 진료비' },
  { key: 'benefit_amount', label: '혜택받은 금액' },
  { key: 'self_cost', label: '내가 낸 의료비' },
]

// 표 제목으로 문서 종류를 가른다
export const DOSE_PDF_TITLE = '처방조제정보'
export const VISIT_PDF_TITLE = '기본진료정보'

// ---- 민감정보 수집·이용 동의 ----
// 동의서 버전 (시행일). backend/app/services/consents.py의 CURRENT_CONSENT_VERSION과 반드시 같다.
export const CONSENT_VERSION = '2026-12-10'

export const CONSENT_TITLE = '민감정보(건강정보) 수집·이용 동의서 (U-Fill 약 가져오기)'

// 불러오기 버튼을 누르면 이 전문을 모달로 보여주고, 동의해야 파싱으로 넘어간다
export const CONSENT_FULL_TEXT = `U-Fill은 「개인정보 보호법」 제23조에 따라 아래와 같이 민감정보를 수집·이용합니다.

1. 수집·이용 목적
심평원 진료정보 기반 복약 내역 등록·조회, 하루 복용 일정 정리, 병용금기·효능군중복 경고, 복용 요약 제공

2. 수집 항목
진료일자, 진료기관·진료과, 입원·외래 구분 / 주상병코드·주상병명, 내원일수, 진료비(총액·혜택액·본인부담액) / 처방·조제 약품명·성분명, 1회 투약량, 1일 투여횟수, 총 투약일수

3. 민감정보 고지
위 항목 중 상병·처방 정보는 건강에 관한 정보로서 민감정보에 해당합니다.

4. 보유·이용 기간
서비스 이용 기간(회원 탈퇴 시 지체 없이 파기). 파일 원본·비밀번호(생년월일)는 브라우저에서만 처리하고 서버에 저장하지 않습니다.

5. 동의 거부 및 철회
동의를 거부할 수 있으며, 거부 시 약 가져오기를 이용할 수 없습니다. 동의 후에도 언제든 철회할 수 있으며, 철회 시 저장된 진료·투약 정보를 삭제합니다.

시행일: 2026년 12월 10일 / U-Fill (수업 프로젝트)`
