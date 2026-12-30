import type * as React from 'react'
import { part, tone as toneOf } from '@/lib/parts'
import { cn } from '@/lib/utils'

type DotTone = 'accent' | 'alert' | 'warn' | 'ink' | 'ok' | 'ghost'

const dotTone: Record<DotTone, string> = {
  accent: 'bg-accent',
  alert: 'bg-alert',
  warn: 'bg-warn',
  ink: 'bg-ink',
  ok: 'bg-ok',
  /** A quiet mark that only holds a place (an idle row's bullet). */
  ghost: 'bg-ink-ghost',
}

/** The pulse's halo takes the dot's own colour: a green dot never rings blue. */
const pulseTone: Record<DotTone, string> = {
  accent: '[--pulse-dot-color:var(--color-accent)]',
  alert: '[--pulse-dot-color:var(--color-alert)]',
  warn: '[--pulse-dot-color:var(--color-warn)]',
  ink: '[--pulse-dot-color:var(--color-ink)]',
  ok: '[--pulse-dot-color:var(--color-ok)]',
  ghost: '[--pulse-dot-color:var(--color-ink-ghost)]',
}

interface StatusDotProps extends React.HTMLAttributes<HTMLSpanElement> {
  tone?: DotTone
  pulse?: boolean
}

export function StatusDot({
  tone = 'accent',
  pulse,
  className,
  ...props
}: StatusDotProps) {
  return (
    <span
      aria-hidden
      {...part('status-dot')}
      {...toneOf(tone)}
      className={cn(
        'inline-block size-1.5 rounded-full shrink-0',
        dotTone[tone],
        pulse && ['pulse-dot', pulseTone[tone]],
        className,
      )}
      {...props}
    />
  )
}
