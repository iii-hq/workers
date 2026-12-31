import { StatusDot } from '@/components/ui/StatusDot'
import type { ItemChecks, KnownChecks } from '@/lib/known-checks'
import {
  type CheckCounts,
  type ChecksState,
  checksLabel,
  checksShort,
  checksState,
} from '@/lib/pull-request-checks'
import { cn } from '@/lib/utils'

const TONE = { fail: 'alert', pending: 'accent', pass: 'ok' } as const

/** The dot of a pull request's checks. It pulses while any run, a failure
    beside them too; `old` ones are only the last known. */
export function ChecksDot({
  state,
  running,
  old,
}: {
  state: ChecksState
  running: boolean
  old?: boolean
}) {
  const pulse = running && !old
  return (
    <StatusDot
      tone={old ? 'ghost' : TONE[state]}
      pulse={pulse}
      // The number stands 4px beside it.
      className={pulse ? '[--pulse-dot-reach:3px]' : undefined}
    />
  )
}

/** What the dot and the number say, for a tooltip and a screen reader:
    "checks: 9 of 22 running, in 2 of 3 open pull requests". `of` names them. */
export function checksWords(
  { counts, known, of, last }: KnownChecks & Pick<Partial<ItemChecks>, 'last'>,
  noun = 'pull requests',
): string {
  const age =
    last === 'all' ? ', last known' : last ? ', partly last known' : ''
  const words = `checks${age}: ${checksLabel(counts).replace(/^checks /, '')}`
  if (of === 1) return words
  return `${words}, in ${known === of ? `all ${of}` : `${known} of ${of}`} open ${noun}`
}

/** The dot with the short form of the counts behind it, or the dot alone.
    Say `checksWords` beside it: this is for the eye only. It is grey when
    checks ran at the last reading and nobody knows how they are now. */
export function ChecksMark({
  counts,
  runningNow,
  dotOnly = false,
  shortClassName,
}: {
  counts: CheckCounts
  /** Of those running, how many were seen lately. */
  runningNow: number
  dotOnly?: boolean
  /** For a place that hides the number when it gets narrow. */
  shortClassName?: string
}) {
  const short = dotOnly ? null : checksShort(counts)
  const state = checksState(counts)
  return (
    <span aria-hidden className="inline-flex shrink-0 items-center gap-1">
      <ChecksDot
        state={state}
        running={runningNow > 0}
        old={state === 'pending' && runningNow === 0}
      />
      {short ? (
        <span className={cn('tabular-nums', shortClassName)}>{short}</span>
      ) : null}
    </span>
  )
}
