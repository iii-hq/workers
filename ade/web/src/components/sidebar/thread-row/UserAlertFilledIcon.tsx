import type { SVGProps } from 'react'

/**
 * From T3 Code (apps/web/src/components/Icons.tsx at b4740588a99,
 * `UserAlertFilledIcon`). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 * A person with an exclamation mark, filled.
 */
export function UserAlertFilledIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="currentColor"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      {...props}
    >
      <circle cx="10" cy="8" r="4" />
      <path d="M2 21a8 8 0 0 1 12-6.9V21z" />
      <path d="M20 13v4.5M20 21h.01" fill="none" />
    </svg>
  )
}
