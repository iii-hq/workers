import type { ReactNode } from 'react'

/** The small sheet a look is sketched on: 96 by 56. */
export function Sketch({ children }: { children: ReactNode }) {
  return (
    <svg
      viewBox="0 0 96 56"
      aria-hidden="true"
      className="h-14 w-24 rounded-sm bg-popover ring-1 ring-popover-edge"
      fill="currentColor"
    >
      {children}
    </svg>
  )
}
