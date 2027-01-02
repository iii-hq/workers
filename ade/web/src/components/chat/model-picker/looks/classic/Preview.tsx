import { Sketch } from '../Sketch'

const ROWS = [14, 22, 30]

export function Preview() {
  return (
    <Sketch>
      <path
        d="M24.5 0V56M10 44.5H86M24.500 9.500H86"
        stroke="currentColor"
        strokeOpacity={0.18}
      />
      {ROWS.map((y) => (
        <g key={y} opacity={0.35}>
          <rect x="15" y={y - 1} width="5" height="5" rx="1" />
          <rect x="29" y={y - 1} width="5" height="5" rx="1" />
          <rect x="37" y={y} width="26" height="2.5" rx="1" />
        </g>
      ))}
      <path
        d="M78 15.250L79.500 16.750L82.500 13.500"
        fill="none"
        stroke="currentColor"
      />
      <rect x="29" y="38" width="52" height="3" rx="1.5" opacity={0.25} />
      <rect x="29" y="38" width="28" height="3" rx="1.5" />
    </Sketch>
  )
}
