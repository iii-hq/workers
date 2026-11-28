const DOTS = [0, 350.1, 700.21]

/** The iii mark: three dots over three stems (iii.dev's header). */
export function IiiLogo({ className }: { className?: string }) {
  return (
    <svg viewBox="0 -140 933.61 1190.31" aria-hidden="true" focusable="false" className={className} fill="currentColor">
      {DOTS.map((x) => (
        <g key={x}>
          <rect x={x} width="233.4" height="233.4" />
          <rect x={x} y="350.1" width="233.4" height="700.21" />
        </g>
      ))}
    </svg>
  )
}
