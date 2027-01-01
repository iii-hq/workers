import { Clock3 } from '@iii-workers/icons'
import type * as React from 'react'
import { part, tone as toneOf } from '@/lib/parts'
import { formatElapsed } from '@/lib/relative-time'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

export interface ActivityMetadataProps
  extends Omit<React.HTMLAttributes<HTMLDivElement>, 'children'> {
  createdAt?: number | null
  identifier?: string | null
  now?: number
}

export function ActivityMetadata({
  createdAt,
  identifier,
  now = Date.now(),
  className,
  ...props
}: ActivityMetadataProps) {
  const createdAge = formatElapsed(createdAt, now)
  if (!createdAge && !identifier) return null

  return (
    <div
      className={cn(
        'flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 font-sans text-base text-ink-ghost sm:text-xs',
        className,
      )}
      {...props}
    >
      {createdAge ? (
        <span className="inline-flex shrink-0 items-center gap-1.5 tabular-nums">
          <Clock3 aria-hidden className="size-5 h-lh shrink-0 sm:size-4" />
          <span>
            {createdAge === 'just now' ? createdAge : `${createdAge} ago`}
          </span>
        </span>
      ) : null}
      {createdAge && identifier ? <span aria-hidden>·</span> : null}
      {identifier ? (
        <span className="min-w-0 truncate font-mono" title={identifier}>
          ID: {compactActivityId(identifier)}
        </span>
      ) : null}
    </div>
  )
}

export function compactActivityId(id: string): string {
  if (id.length <= 22) return id
  return `${id.slice(0, 11)}…${id.slice(-8)}`
}

export interface MetaRowItem {
  label: React.ReactNode
  value: React.ReactNode
  /** Colour of the value: status inks, or `ink` (default). */
  tone?: 'ink' | 'ok' | 'warn' | 'alert' | 'accent'
}

const META_TONE = {
  ink: 'text-ink',
  ok: 'text-ok',
  warn: 'text-warn',
  alert: 'text-alert',
  accent: 'text-accent-ink',
} as const

export interface MetaRowProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Label/value pairs, values in mono; free-form children (chips) follow. */
  items?: readonly MetaRowItem[]
}

/** The wrapping metadata strip a function-call card opens with. */
export function MetaRow({
  items,
  children,
  className,
  ...props
}: MetaRowProps) {
  return (
    <div
      {...part('meta-row')}
      className={cn(
        'flex flex-wrap items-center gap-1.5 border-b border-border px-3 py-1.5',
        className,
      )}
      {...props}
    >
      {items?.map((item, index) => (
        <span
          // biome-ignore lint/suspicious/noArrayIndexKey: position is the identity
          key={index}
          className="inline-flex items-center gap-1 font-sans text-xs text-ink-faint"
        >
          <span>{item.label}</span>
          <span className={cn('font-mono', META_TONE[item.tone ?? 'ink'])}>
            {item.value}
          </span>
        </span>
      ))}
      {children}
    </div>
  )
}

export interface ActionLineProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Leading 16 px icon (a Lucide element). */
  icon: React.ReactNode
  tone?: 'accent' | 'warn' | 'ink'
}

const ACTION_TONE = {
  accent: 'text-accent-ink',
  warn: 'text-warn',
  ink: 'text-ink',
} as const

/** One action a card reports (`→ url`, `ƒ function`): icon in the tone, body in ink,
 *  on the card's own surface (a hairline between lines, no band of its own). */
export function ActionLine({
  icon,
  tone = 'accent',
  children,
  className,
  ...props
}: ActionLineProps) {
  return (
    <div
      {...part('action-line')}
      {...toneOf(tone)}
      className={cn(
        'flex items-start gap-2 border-b border-border px-3 py-2',
        className,
      )}
      {...props}
    >
      <span
        aria-hidden
        className={cn(
          'flex h-lh shrink-0 items-center [&>svg]:size-4',
          ACTION_TONE[tone],
        )}
      >
        {icon}
      </span>
      {/* Wrap at word boundaries; break inside a word only when one (a long
 function id) cannot fit the line on its own. */}
      <div className="min-w-0 text-ink [overflow-wrap:anywhere]">
        {children}
      </div>
    </div>
  )
}
