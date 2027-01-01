import type * as React from 'react'
import { PILL_TONE } from '@/components/chat/sandbox/shared'
import { Chip as ToneChip } from '@/components/ui/Chip'
import { Prompt } from '@/components/ui/Prompt'
import { cn } from '@/lib/utils'

/** A small mono pill used for header chips (image / workdir / lang).
 Distinct from `Badge` (which is text-only) — Chip carries a key
 and value pair separated by a hair line. */
interface ChipProps {
  label?: string
  children: React.ReactNode
  className?: string
}

export function Chip({ label, children, className }: ChipProps) {
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1.5 rounded-sm border border-border px-1.5 py-0.5',
        'font-mono text-xs text-ink',
        className,
      )}
    >
      {label ? <span className="iii-ui-eyebrow">{label}</span> : null}
      <span className="tabular-nums">{children}</span>
    </span>
  )
}

interface TerminalProps {
  /** Single-line command shown to the right of the `$` prompt. */
  command?: React.ReactNode
  /** Pulsing prompt + `calling…` shimmer in place of stdout. */
  running?: boolean
  /** Optional chip row above the body. */
  chips?: React.ReactNode
  /** Body region — usually `<AnsiOutput>` or a code block. */
  children?: React.ReactNode
  /** Footer pill row (exit code, duration, timed-out). */
  footer?: React.ReactNode
  className?: string
}

/**
 * Shared terminal chrome. The exec card sets `command`, `chips`,
 * `<AnsiOutput>`, and `footer`. `sandbox::run` reuses the chrome
 * with an extra code-preview pane in the body slot. `fs::read`
 * borrows just the header + body styling (no command line).
 */
export function Terminal({
  command,
  running,
  chips,
  children,
  footer,
  className,
}: TerminalProps) {
  return (
    <div className={cn('chat-call-view', className)} data-keep-mono>
      {command !== undefined ? (
        <div className=" border-b border-border px-3 py-2 flex flex-wrap items-center gap-x-3 gap-y-1.5">
          <span className="font-mono text-body text-ink whitespace-pre-wrap break-all">
            <Prompt symbol="$" className={running ? 'animate-pulse' : ''} />
            <span className="ml-2">{command}</span>
          </span>
          {chips ? (
            <span className="flex flex-wrap items-center gap-1.5 ml-auto">
              {chips}
            </span>
          ) : null}
        </div>
      ) : chips ? (
        <div className=" border-b border-border px-3 py-2 flex flex-wrap items-center gap-1.5">
          {chips}
        </div>
      ) : null}

      {running ? (
        <div className="bg-muted px-3 py-3 font-mono text-body leading-[1.55] text-ink-faint italic">
          calling…
        </div>
      ) : (
        children
      )}

      {footer ? (
        <div className=" border-t border-border px-3 py-1.5 flex flex-wrap items-center gap-2">
          {footer}
        </div>
      ) : null}
    </div>
  )
}

/** Standardised footer pill — like a chip, but always tabular-nums. */
interface FooterPillProps {
  tone?: keyof typeof PILL_TONE
  children: React.ReactNode
}

export function FooterPill({ tone = 'default', children }: FooterPillProps) {
  return (
    <ToneChip tone={PILL_TONE[tone]}>
      <span className="tabular-nums">{children}</span>
    </ToneChip>
  )
}
