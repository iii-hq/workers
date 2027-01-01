import type { ReactNode } from 'react'
import { type ChipTone, Chip as ToneChip } from '@/components/ui/Chip'
import { cn } from '@/lib/utils'

// The card strip and action line are shared with worker UI now.
export { ActionLine, MetaRow } from '@/components/ui/ActivityMetadata'

export function Chip({
  children,
  className,
}: {
  children: ReactNode
  className?: string
}) {
  return (
    <span
      className={cn(
        'inline-flex items-center rounded-sm border border-border px-1.5 py-0.5 font-mono text-xs text-ink-faint',
        className,
      )}
    >
      {children}
    </span>
  )
}

export const PILL_TONE = {
  default: 'neutral',
  accent: 'accent',
  warn: 'warning',
  alert: 'danger',
} as const satisfies Record<string, ChipTone>

export function StatusPill({
  label,
  variant = 'default',
}: {
  label: string
  variant?: keyof typeof PILL_TONE
}) {
  return <ToneChip tone={PILL_TONE[variant]}>{label}</ToneChip>
}
