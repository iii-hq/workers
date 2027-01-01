import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { Gauge, TrendingDown, TrendingUp, X } from '@iii-workers/icons'
import { type CSSProperties, Fragment } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import type { OpenUsageLimits } from '@/hooks/use-usage-limits'
import {
  type AccountLimits,
  type LimitPace,
  type LimitWindowReading,
  PACE_WORDS,
  paceOf,
  readingNote,
  timeLeft,
  usedNow,
  windowAt,
  windowNote,
  windowSpoken,
} from '@/lib/account-limits'
import { level, type TimeStyle } from '@/lib/claude-accounts-words'

const PACE_ICON: Record<LimitPace, typeof Gauge> = {
  ahead: TrendingUp,
  on: Gauge,
  under: TrendingDown,
}

const FILL = { normal: 'bg-ink', high: 'bg-warn', full: 'bg-alert' } as const

/** How much is used, and a line where even use would be: T3 Code's bar. */
function WindowBar({
  window,
  now,
}: {
  window: LimitWindowReading
  now: number
}) {
  const left = timeLeft(window, now)
  const used = usedNow(window)
  const even =
    left === null ? null : `clamp(3px, ${100 - left}%, calc(100% - 3px))`
  const places = {
    '--used': `${used ?? 0}%`,
    '--even': even,
  } as CSSProperties
  return (
    <span aria-hidden className="relative h-6" style={places}>
      <span className="absolute inset-x-0 inset-y-2 rounded-full bg-border" />
      <span
        className={`absolute inset-y-2 left-0 w-(--used) rounded-full ${FILL[level(window)]}`}
      />
      {even ? (
        // In a gap of the bar, so that the line shows on any fill.
        <span className="absolute inset-y-1 left-(--even) w-0.5 -translate-x-1/2 rounded-full bg-ink-faint ring-2 ring-popover" />
      ) : null}
    </span>
  )
}

function Account({
  account,
  named,
  mine,
  failed,
  times,
}: {
  account: AccountLimits
  /** There are several: each says whose it is. */
  named: boolean
  /** The one this chat runs on. */
  mine: boolean
  failed: boolean
  times: TimeStyle
}) {
  useDateTimeFormat()
  const note = readingNote(account, times, failed)
  return (
    <section
      data-usage-account={account.id}
      aria-label={account.name}
      className="flex min-w-0 flex-col gap-0.5"
    >
      {named ? (
        <h4 className="truncate text-xs text-ink-faint">
          {[mine ? 'This chat' : null, account.name, account.plan]
            .filter(Boolean)
            .join(' · ')}
        </h4>
      ) : null}
      {account.usage && account.usage.windows.length > 0 ? (
        <div className="grid grid-cols-2 items-center gap-x-3 gap-y-0.5 text-xs @md:grid-cols-[minmax(0,11rem)_minmax(3rem,1fr)_auto]">
          {account.usage.windows.map((read) => {
            const window = windowAt(read, times.now)
            const pace = paceOf(window, times.now)
            const used = usedNow(window)
            const Pace = pace ? PACE_ICON[pace] : null
            return (
              <Fragment key={window.label}>
                <span className="sr-only">{windowSpoken(window, times)}</span>
                <span aria-hidden className="flex min-w-0 items-center gap-2">
                  <span className="min-w-0 text-ink-faint @md:truncate">
                    {window.label}
                  </span>
                  <span className="ml-auto shrink-0 font-medium text-ink tabular-nums">
                    {used === null ? 'Unknown' : `${used}%`}
                  </span>
                </span>
                <WindowBar window={window} now={times.now} />
                <span
                  aria-hidden
                  className="col-span-2 mb-1 flex items-center gap-2 whitespace-nowrap text-ink-faint tabular-nums @md:col-span-1 @md:mb-0"
                >
                  {Pace && pace ? (
                    <span title={PACE_WORDS[pace]} className="inline-flex">
                      <Pace className="size-4" />
                    </span>
                  ) : null}
                  <span className="shrink-0 @md:ml-auto">
                    {windowNote(window, times)}
                  </span>
                </span>
              </Fragment>
            )
          })}
        </div>
      ) : null}
      {note ? <p className="text-xs text-ink-faint">{note}</p> : null}
    </section>
  )
}

/**
 * What `/usage-limits` shows above the composer, after T3 Code's panel: per
 * window how much of the plan is used and when it is back. This chat's
 * account comes first; the others say where there is room.
 */
export function UsageLimitsPanel({
  limits,
  current,
  onClose,
}: {
  limits: OpenUsageLimits
  /** The account this chat runs on; null: the default. */
  current: string | null
  onClose: () => void
}) {
  const { family, reading, failed } = limits
  // Only the words move on by themselves; figures are read on opening.
  const now = useRelativeClock(0)
  const first = current ?? family.defaultAccount
  const accounts = [
    ...family.accounts.filter(({ id }) => id === first),
    ...family.accounts.filter(({ id }) => id !== first),
  ]
  const single = accounts.length === 1 ? accounts[0] : null
  return (
    <section
      data-usage-limits={family.id}
      aria-label="Usage limits"
      aria-busy={reading}
      className="@container relative mb-2 flex max-h-80 flex-col gap-2 overflow-y-auto rounded-lg border border-border bg-popover px-4 py-3 font-inter"
    >
      <header className="flex items-start gap-2.5">
        <Gauge aria-hidden className="mt-0.5 size-4 shrink-0 text-ink-faint" />
        <div className="min-w-0 flex-1">
          <h3 className="text-sm font-medium text-ink">Usage limits</h3>
          <p role="status" className="truncate text-xs text-ink-faint">
            {[
              family.name,
              single ? single.plan : `${accounts.length} accounts`,
              reading ? 'reading…' : null,
            ]
              .filter(Boolean)
              .join(' · ')}
          </p>
        </div>
        <IconButton label="Close usage limits" size="sm" onClick={onClose}>
          <X aria-hidden className="size-4" />
        </IconButton>
      </header>
      <div className="flex flex-col gap-2 pl-6.5">
        {accounts.map((account) => (
          <Account
            key={account.id}
            account={account}
            named={!single}
            mine={account.id === first}
            failed={
              failed !== null &&
              (account.usage?.asOfMs ?? 0) <= (failed.get(account.id) ?? 0)
            }
            times={{ now }}
          />
        ))}
      </div>
    </section>
  )
}
