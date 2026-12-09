// 약 종류 (백엔드 DrugKind와 같은 값)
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
