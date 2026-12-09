// 약 종류 (백엔드 DrugKind와 같은 값)
// 동물용 약 허가 상태 중 경고로 보여줄 값 (백엔드 animal_csv.UNLISTED와 같게)
export const PERMIT_UNLISTED = '2023 허가 목록에 없음'
// 실제 취소 여부 자료는 없어 '취소 가능성'으로만 안내한다
export const PERMIT_UNLISTED_LABEL = '허가 취소 가능 · 2023년 허가 목록에 없음'

export const KIND_LABELS = { human: '사람 약', animal: '동물용 약', supplement: '건강기능식품' }

// 복용 시간대 (백엔드 TimeSlot과 같은 값, 순서 유지)
export const TIME_SLOTS = ['아침', '점심', '저녁', '자기전']
