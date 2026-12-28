// 약 종류 (백엔드 DrugKind와 같은 값)
// 동물용 약 허가 상태 중 경고로 보여줄 값 (백엔드 animal_csv.UNLISTED와 같게)
export const PERMIT_UNLISTED = '2023 허가 목록에 없음'
// 실제 취소 여부 자료는 없어 '취소 가능성'으로만 안내한다
export const PERMIT_UNLISTED_LABEL = '허가 취소 가능 · 2023년 허가 목록에 없음'

export const KIND_LABELS = { human: '사람 약', animal: '동물용 약', supplement: '건강기능식품' }

// 복용 시간대 (백엔드 TimeSlot과 같은 값, 순서 유지)
export const TIME_SLOTS = ['아침', '점심', '저녁', '자기전']

// 시간대 → 시 매핑 (타임라인에서 블록 위치 계산용)
export const SLOT_HOURS = {
  '아침': [8],    // 08:00
  '점심': [12],   // 12:00
  '저녁': [18],   // 18:00
  '자기전': [22], // 22:00
}

// 조합확인 목록에서 한 번에 고를 수 있는 약 수. 서버 backend/app/schemas/interactions.py의 drug_ids 상한(20)보다 크지 않게
export const MAX_COMBO_DRUGS = 10

// 한 질문에 함께 물을 수 있는 약 이름 수 (AI 채팅 사진에서 고른 약). 서버 backend/app/schemas/chat.py의 MAX_DRUG_NAMES와 같게
export const MAX_DRUG_NAMES = 20

// 마약류 구분 (식약처 허가정보 NARCOTIC_KIND_CODE, 서버 drugs.narcotic_kind). ''·null이면 표시하지 않음
const NARCOTIC_NAMES = { 향정: '향정신성의약품', 마약: '마약', 대마: '대마' }
export function narcoticLabel(kind) {
  if (!kind) return ''
  return `마약류(${NARCOTIC_NAMES[kind] ?? kind})`
}

// 식약처 의약품안전나라의 약 상세 주소 (서버 providers/drug_label/mfds.py의 DETAIL_URL과 같게).
// 품목기준코드(숫자 9자리)가 있는 사람 약만. 동물용 약의 item_code는 우리가 붙인 코드('AN-…')라 식약처에 없어 빈 값을 준다
export function mfdsDetailUrl(item) {
  if (item?.kind !== 'human' || !/^\d{9}$/.test(item.item_code ?? '')) return ''
  return `https://nedrug.mfds.go.kr/pbp/CCBBB01/getItemDetail?itemSeq=${item.item_code}`
}
