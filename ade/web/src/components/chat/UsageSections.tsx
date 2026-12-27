import { formatDateTime } from '@iii-dev/console-ui/format'
import { Clock, Gauge } from '@iii-workers/icons'
import { useState } from 'react'
import { FactMeter } from '@/components/ui/FactCard'
import type { ChatLimits } from '@/hooks/use-chat-limits'
import type { ContextSnapshot } from '@/hooks/use-context-snapshot'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import { formatTokens, meterLine, tickRatio } from '@/lib/autocompact'
import type { AccountUsage, UsageWindow } from '@/lib/backend/account-usage'
import {
  contextTone,
  leftOf,
  leftText,
  limitTone,
  orderedWindows,
  readText,
  startsAgain,
  type UsageTone,
  windowName,
} from '@/lib/usage-words'
import { cn } from '@/lib/utils'
import { Row, Section } from './context-panel-parts'

export const TONE_TEXT: Record<UsageTone, string> = {
  normal: 'text-ink-faint',
  warn: 'text-warn-strong',
  danger: 'text-alert-strong',
}
const TONE_ACCENT: Record<UsageTone, string> = {
  normal: 'var(--color-accent)',
  warn: 'var(--color-warn)',
  danger: 'var(--color-alert)',
}

/** Whether there is anything to say of a chat's limits. */
export function hasLimits({ usage, wait }: ChatLimits): boolean {
  return wait !== null || (usage?.windows.length ?? 0) > 0
}

/** What is left of the limits of the account this chat runs on. */
export function LimitsSection({ limits }: { limits: ChatLimits }) {
  const { usage, wait } = limits
  const now = useRelativeClock(usage?.as_of_ms ?? wait?.until_ms)
  const windows = usage ? orderedWindows(usage) : []
  const [first] = windows
  return (
    <Section
      id="limits"
      label="Limits"
      brief={
        first ? (
          <span
            className={cn('truncate', TONE_TEXT[limitTone(leftOf(first, now))])}
          >
            {windowName(first)} · {leftText(leftOf(first, now))}
          </span>
        ) : null
      }
    >
      {wait && wait.until_ms > now ? (
        <div className="flex items-center gap-2 px-3 py-1.5 text-xs text-ink">
          <Clock aria-hidden className="size-4 shrink-0 text-ink-faint" />
          {wait.provider_named ? 'Goes on by itself at' : 'Tries again at'}{' '}
          {formatDateTime(wait.until_ms, {
            date: false,
            time: { hour: '2-digit', minute: '2-digit' },
          })}
        </div>
      ) : null}
      {usage && first ? (
        <Windows usage={usage} windows={windows} first={first} now={now} />
      ) : null}
    </Section>
  )
}

function Windows({
  usage,
  windows,
  first,
  now,
}: {
  usage: AccountUsage
  windows: readonly UsageWindow[]
  first: UsageWindow
  now: number
}) {
  const [open, setOpen] = useState(false)
  const read = readText(usage, now)
  return (open ? windows : [first]).map((window) => {
    const left = leftOf(window, now)
    const tone = limitTone(left)
    const name = windowName(window)
    const main = window === first
    const notes = [
      open && left !== null ? startsAgain(window, now) : null,
      main ? read : null,
    ].filter(Boolean)
    const text = (
      <>
        {name} ·{' '}
        <span className={left === null ? undefined : TONE_TEXT[tone]}>
          {leftText(left)}
        </span>
      </>
    )
    const description = notes.length > 0 ? notes.join(' · ') : undefined
    return (
      <div key={JSON.stringify([window.kind, window.model, window.group?.id])}>
        <Row
          icon={<Gauge aria-hidden />}
          label={text}
          description={description}
          aria-expanded={main ? open : undefined}
          onActivate={main ? () => setOpen((current) => !current) : undefined}
        />
        {left === null ? null : (
          <Meter value={left} tone={tone} label={`${name}, ${left}% left`} />
        )}
      </div>
    )
  })
}

export function Meter({
  value,
  tone,
  label,
  tick,
}: {
  value: number
  tone: UsageTone
  label: string
  tick?: number | null
}) {
  return (
    <div className="px-3 pt-0.5 pb-2">
      <FactMeter
        value={value}
        accent={TONE_ACCENT[tone]}
        label={label}
        tick={tick}
      />
    </div>
  )
}

/** How full the chat's context is: the row the header's chip reads. */
export function ContextWindowSection({
  snapshot: { total, usable, autocompact },
}: {
  snapshot: ContextSnapshot
}) {
  const used = usable > 0 ? Math.round((total / usable) * 100) : null
  const tone = contextTone(usable > 0 ? (total / usable) * 100 : 0)
  const text =
    used === null
      ? `${formatTokens(total)} tokens`
      : `${formatTokens(total)} of ${formatTokens(usable)}`
  const tick = tickRatio(autocompact?.effective_tokens, usable)
  return (
    <Section
      id="context"
      label="Context window"
      brief={<span className={cn('truncate', TONE_TEXT[tone])}>{text}</span>}
    >
      <div
        className="flex items-baseline gap-2 px-3 py-1 text-sm text-ink"
        title={
          used === null
            ? undefined
            : `${total.toLocaleString('en-US')} of ${usable.toLocaleString('en-US')} tokens`
        }
      >
        <span className="min-w-0 flex-1 truncate">{text}</span>
        {used === null ? null : (
          <span className={cn('text-xs tabular-nums', TONE_TEXT[tone])}>
            {used}% used
          </span>
        )}
      </div>
      {used === null ? null : (
        <Meter
          value={used}
          tone={tone}
          label={`Context, ${used}% used`}
          tick={tick === null ? null : tick * 100}
        />
      )}
      {tick === null ? null : (
        <p className="px-3 pb-1 text-xs text-ink-faint">
          {meterLine(
            autocompact?.effective_tokens ?? null,
            autocompact?.rule ?? null,
          )}
        </p>
      )}
    </Section>
  )
}
