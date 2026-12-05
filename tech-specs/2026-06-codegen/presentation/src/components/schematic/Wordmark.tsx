import { cn } from '@/lib/utils'

/**
 * the iii wordmark: three "i"s, each a 2 × 2 dot over a 2 × 5 stem, 1 apart,
 * on the designer's 8 × 8 grid (here doubled), all in ink.
 * `.github/scripts/iii_mark.py` checks these numbers in CI.
 */
export function Wordmark({ className }: { className?: string }) {
  return (
    <svg
      aria-label="iii"
      role="img"
      viewBox="0 0 16 16"
      className={cn('h-[18px] w-auto fill-ink', className)}
    >
      <rect x="0" y="0" width="4" height="4" />
      <rect x="0" y="6" width="4" height="10" />
      <rect x="6" y="0" width="4" height="4" />
      <rect x="6" y="6" width="4" height="10" />
      <rect x="12" y="0" width="4" height="4" />
      <rect x="12" y="6" width="4" height="10" />
    </svg>
  )
}
