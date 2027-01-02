import type { ReactNode } from 'react'

/** A line across the transcript with a few words in it. */
export function TranscriptDivider({
  label,
  icon,
  ...data
}: {
  label: string
  icon?: ReactNode
  'data-harness-switch'?: string
}) {
  return (
    // biome-ignore lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: a static, non-focusable separator that carries its label text, which an <hr> cannot hold
    <div
      // biome-ignore lint/a11y/useAriaPropsForRole: aria-valuenow is required of a focusable separator only
      role="separator"
      aria-label={label}
      {...data}
      className="my-2 flex items-center gap-3"
    >
      <span className="h-px flex-1 bg-edge" aria-hidden="true" />
      <span className="flex items-center gap-1.5 text-xs text-ink-faint">
        {icon}
        {label}
      </span>
      <span className="h-px flex-1 bg-edge" aria-hidden="true" />
    </div>
  )
}
