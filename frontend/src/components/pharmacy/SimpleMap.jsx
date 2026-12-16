import { STATUS, distanceText } from './pharmacyFormat.js'

const HALF = 200 // 그림 가운데에서 끝까지
const DRAW = 175 // 가장 먼 약국을 그리는 거리
const METERS_PER_DEGREE = 111320

// 카카오맵 키가 없거나 지도를 못 불러왔을 때 쓰는 간이 지도:
// 길·건물 없이 찾는 위치(가운데)에서 약국까지의 방향과 거리만 보여 준다
export default function SimpleMap({ center, items, radius, selectedId, onSelect }) {
  const scale = DRAW / radius
  const points = items.map((p) => ({
    ...p,
    x: (p.lng - center.lng) * METERS_PER_DEGREE * Math.cos((center.lat * Math.PI) / 180) * scale,
    y: -(p.lat - center.lat) * METERS_PER_DEGREE * scale,
  }))
  // 고른 약국이 가려지지 않게 맨 나중에 그린다
  points.sort((a, b) => (a.id === selectedId) - (b.id === selectedId))

  return (
    <svg viewBox={`${-HALF} ${-HALF} ${HALF * 2} ${HALF * 2}`} className="h-full w-full bg-slate-50" role="group" aria-label="약국 간이 지도">
      {[0.5, 1].map((r) => (
        <g key={r}>
          <circle r={DRAW * r} fill="none" stroke="#cbd5e1" strokeDasharray="4 4" />
          <text y={-DRAW * r - 4} textAnchor="middle" fontSize="10" fill="#64748b">
            {distanceText(radius * r)}
          </text>
        </g>
      ))}
      <text x={HALF - 8} y={-HALF + 16} textAnchor="end" fontSize="11" fill="#64748b">
        위쪽이 북쪽
      </text>
      <circle r="7" fill="#2563eb" stroke="#fff" strokeWidth="2" />
      {points.map((p) => {
        const selected = p.id === selectedId
        return (
          <g
            key={p.id}
            transform={`translate(${p.x} ${p.y})`}
            className="cursor-pointer"
            role="button"
            tabIndex={0}
            aria-label={`${p.name} ${distanceText(p.distance_m)}`}
            onClick={() => onSelect(p.id)}
            onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && (e.preventDefault(), onSelect(p.id))}
          >
            <circle r={selected ? 10 : 6} fill={STATUS[p.status].pin} stroke="#fff" strokeWidth="1.5" />
            {selected && (
              <text
                y={p.y < -DRAW + 20 ? 24 : -15}
                textAnchor={p.x > 100 ? 'end' : p.x < -100 ? 'start' : 'middle'}
                fontSize="13"
                fontWeight="700"
                fill="#0f172a"
                stroke="#f8fafc"
                strokeWidth="4"
                paintOrder="stroke"
              >
                {p.name}
              </text>
            )}
          </g>
        )
      })}
    </svg>
  )
}
