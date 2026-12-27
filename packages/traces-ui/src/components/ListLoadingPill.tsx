import { Loader2 } from '@iii-workers/icons'

/**
 * Floats over a dimmed list while the answer to a new question loads: the
 * rows below are the previous answer, and this says so. The parent is
 * `relative`; the pill sits outside the dimmed layer so it stays legible.
 */
export function ListLoadingPill({ label }: { label: string }) {
  return (
    <div
      role="status"
      className="pointer-events-none absolute top-2 left-1/2 z-10 flex h-7 -translate-x-1/2 items-center gap-1.5 rounded-full bg-card px-3 font-inter text-xs text-muted-foreground shadow-sm ring-1 ring-card-edge"
    >
      <Loader2 className="size-4 animate-spin" aria-hidden />
      {label}
    </div>
  )
}
