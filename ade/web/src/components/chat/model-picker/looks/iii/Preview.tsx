import { Sketch } from '../Sketch'

const ROWS = [14, 24, 34, 44]

export function Preview() {
  return (
    <Sketch>
          {ROWS.map((y, row) => (
            <g key={y} opacity={0.35}>
              {row === 2 ? null : (
                <rect x="8" y={y} width="15" height="2.5" rx="1" />
              )}
              {row === 0 ? null : (
                <rect x="36" y={y} width="18" height="2.5" rx="1" />
              )}
              {row === 1 ? null : (
                <rect x="72" y={y} width="14" height="2.5" rx="1" />
              )}
            </g>
          ))}
          <rect x="8" y="34" width="15" height="2.5" rx="1" />
          <rect x="36" y="14" width="18" height="2.5" rx="1" />
          <rect x="72" y="24" width="14" height="2.5" rx="1" />
          <path
            d="M25 35.25H28Q30 35.25 30 33.25V17.250Q30 15.250 32 15.250H34M56 15.250H64Q66 15.250 66 17.250V23.250Q66 25.250 68 25.250H70"
            fill="none"
            stroke="currentColor"
            strokeOpacity={0.6}
          />
        </Sketch>
  )
}
