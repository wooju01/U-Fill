// 띄어쓰기·대소문자를 무시하고 견준다 ('500 mg' = '500MG')
const compact = (text) => String(text ?? '').replace(/\s+/g, '').toLowerCase()

// 검색 결과(통합 검색 hits, 사람 약·동물용 약 items) 안에서 찾기. 낱말이 여러 개면 모두 적힌 약만.
// 카드에 보이는 글자(제품명·회사·성분·효능군·전문/일반·본문 미리보기)만 봐서, 왜 남았는지 화면에서 알 수 있다
export function refineResults(list, text) {
  const words = (text ?? '').split(/\s+/).map(compact).filter(Boolean)
  if (!words.length) return list
  return list.filter((d) => {
    const written = [d.product_name, d.company_name, d.efficacy_group, d.etc_otc, ...(d.ingredients ?? []), d.snippet]
      .map(compact).join('\n')
    return words.every((w) => written.includes(w))
  })
}
