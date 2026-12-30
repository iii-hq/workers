import { Sketch } from '../Sketch'

const ROWS = [14, 24, 34, 44]

export function Preview() {
  return (
    <Sketch>
          <path
            d="M14.500 0V56M66.500 0V56M14.500 9.500H96"
            stroke="currentColor"
            strokeOpacity={0.18}
          />
          {ROWS.map((y) => (
            <g key={y} opacity={0.35}>
              <rect x="5" y={y - 1} width="5" height="5" rx="1" />
              <rect x="20" y={y} width="24" height="2.5" rx="1" />
              <rect x="71" y={y} width="14" height="2.5" rx="1" />
            </g>
          ))}
          <path
            d="M57 15.250L58.500 16.750L61.500 13.500M88 25.250L89.500 26.750L92.500 23.500"
            fill="none"
            stroke="currentColor"
          />
          <rect x="12.500" y="32.500" width="1.500" height="5" rx=".75" />
        </Sketch>
  )
}
