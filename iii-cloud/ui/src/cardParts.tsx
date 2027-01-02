import { Chip, StatusDot, StatusPanel, type StatusPanelProps } from '@iii-dev/console-ui'
import { CircleAlert, CircleCheck, Info, Loader2, TriangleAlert } from '@iii-workers/icons'
import { useEffect, useLayoutEffect, useState } from 'react'
import type { RowTone, Tone } from './model'

/** The clock, ticking every `everyMs`; `null` does not tick (the value is the one at mount). */
export function useNow(everyMs: number | null = 1000): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (everyMs === null) return
    const t = setInterval(() => setNow(Date.now()), everyMs)
    return () => clearInterval(t)
  }, [everyMs])
  return now
}

const DOT: Record<RowTone, { tone: 'ok' | 'alert' | 'warn' | 'ghost' | 'accent'; pulse?: boolean }> = {
  ok: { tone: 'ok' },
  alert: { tone: 'alert' },
  warn: { tone: 'warn' },
  live: { tone: 'accent', pulse: true },
  edge: { tone: 'ghost' },
}

export function Dot({ tone }: { tone: RowTone | 'ghost' }) {
  const d = tone === 'ghost' ? DOT.edge : DOT[tone]
  // Nothing is there yet (not deployed): a hollow ring (shell.css).
  return <StatusDot tone={d.tone} pulse={d.pulse} data-ring={tone === 'ghost' ? '' : undefined} aria-hidden />
}

/** Spinner for a running check (the shared spin recipe). */
export const Spinner = () => <Loader2 className="iii-ui-spin" aria-hidden />

const TINT: Partial<Record<Tone, string>> = { ok: 'ok', alert: 'alert', warn: 'warn' }

/** A state word with its dot on the status tint (`deployState`, `liveOf`): the word stays ink. `ring`: a hollow dot (not deployed). */
export function StatePill({ state, ring }: { state: { label: string; tone: Tone }; ring?: boolean }) {
  return (
    <Chip className="iii-cloud-state" data-tint={TINT[state.tone]} data-ring={ring ? '' : undefined}>
      <Dot tone={state.tone} />
      {state.label}
    </Chip>
  )
}

const NOTICE_ICON = { info: <Info />, success: <CircleCheck />, warn: <TriangleAlert />, alert: <CircleAlert /> }

/**
 * Moves focus to the place's heading (an `h1`/`h2` with `tabIndex={-1}`): call it when the element that held focus goes
 * away. Returns whether a heading took it.
 */
export function focusPlaceHeading(): boolean {
  // The place the focus is in (the page may hold more than one); else the first.
  const place =
    document.activeElement?.closest('.iii-cloud-main') ?? document.querySelector('.iii-cloud-main') ?? document
  const h = place.querySelector<HTMLElement>('h1[tabindex="-1"], h2[tabindex="-1"]')
  h?.focus()
  return !!h && document.activeElement === h
}

/**
 * The shared StatusPanel with its icon, announced (`role` alert for the alert variant, status otherwise; a `role` prop
 * wins); the scoped class keeps the headline ink (only the tint and icon carry the status). When it goes away with
 * focus inside, focus moves to the place's heading (`focusPlaceHeading`) instead of the page's start.
 */
export function Notice({ variant = 'info', className, headline, ...rest }: StatusPanelProps) {
  // Layout cleanup runs before the node leaves the page, while focus is still inside it.
  useLayoutEffect(
    () => () => {
      const a = document.activeElement
      if (a?.closest('[role="alert"], [role="status"]')) focusPlaceHeading()
    },
    [],
  )
  return (
    <StatusPanel
      variant={variant}
      icon={NOTICE_ICON[variant]}
      className={className}
      role={variant === 'alert' ? 'alert' : 'status'}
      {...rest}
      headline={<span className="iii-cloud-ink">{headline}</span>}
    />
  )
}
