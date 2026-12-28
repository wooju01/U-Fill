import WarningBadge from '../common/WarningBadge.jsx'

// 조합 경고 목록 (병용금기·같은 성분·효능군 중복). 조합 확인 화면과 약 검색의 조합확인 목록이 같이 쓴다
export default function InteractionWarnings({ result }) {
  return (
    <>
      {result.contraindications.map((c, i) => (
        <div key={`c${i}`} className="rounded-lg border border-red-200 bg-white p-4 text-sm">
          <WarningBadge level="danger">병용금기</WarningBadge>
          <p className="mt-1 font-semibold">{c.drug_a} + {c.drug_b}</p>
          <p>{c.ingredient_a} · {c.ingredient_b} — {c.description}</p>
        </div>
      ))}
      {(result.same_ingredients ?? []).map((s, i) => (
        <div key={`s${i}`} className="rounded-lg border border-red-200 bg-white p-4 text-sm">
          <WarningBadge level="danger">같은 성분 중복 · {s.ingredient}</WarningBadge>
          <p className="mt-1 font-semibold">{s.drugs.join(', ')}</p>
          <p>{s.description}</p>
        </div>
      ))}
      {result.duplicates.map((d, i) => (
        <div key={`d${i}`} className="rounded-lg border border-amber-200 bg-white p-4 text-sm">
          <WarningBadge>효능군 중복 · {d.efficacy_group}</WarningBadge>
          <p className="mt-1 font-semibold">{d.drugs.join(', ')}</p>
          <p>{d.description}</p>
        </div>
      ))}
    </>
  )
}
