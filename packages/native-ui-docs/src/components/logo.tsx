/**
 * The iii mark, the designer's geometry (`iii-black.svg`): on an 8 × 8 grid,
 * three 2 × 2 dots over three 2 × 5 stems, 1 apart. `.github/scripts/iii_mark.py`
 * checks these numbers in CI.
 */
const RECTS = [
  { x: 0, y: 0.05, width: 268.94, height: 268.94 },
  { x: 403.4, y: 0.05, width: 268.94, height: 268.94 },
  { x: 806.81, y: 0.05, width: 268.94, height: 268.94 },
  { x: 0, y: 403.45, width: 268.94, height: 672.24 },
  { x: 403.4, y: 403.45, width: 268.94, height: 672.24 },
  { x: 806.81, y: 403.45, width: 268.94, height: 672.24 },
]

/** The iii mark in the text colour. */
export function IiiLogo({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 1075.74 1075.74" aria-hidden="true" focusable="false" className={className} fill="currentColor">
      {RECTS.map((rect) => (
        <rect key={`${rect.x},${rect.y}`} {...rect} />
      ))}
    </svg>
  )
}
