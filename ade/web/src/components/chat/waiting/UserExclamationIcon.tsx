import type { SVGProps } from 'react'

// From T3 Code (apps/web/src/components/UserExclamationIcon.tsx, MIT, notice in
// ade/NOTICE), which has it from Tabler (MIT): Lucide has no person with an
// exclamation mark.
export function UserExclamationIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      {...props}
    >
      <path d="M8 7a4 4 0 1 0 8 0a4 4 0 0 0 -8 0" />
      <path d="M6 21v-2a4 4 0 0 1 4 -4h4c.348 0 .686 .045 1.008 .128" />
      <path d="M19 16v3" />
      <path d="M19 22v.01" />
    </svg>
  )
}
