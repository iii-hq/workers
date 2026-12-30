import { StatusDot } from '@/components/ui/StatusDot'
import type { KnownChecks } from '@/lib/known-checks'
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
  return (
    <StatusDot tone={old ? 'ghost' : TONE[state]} pulse={running && !old} />
  )
}

/** What the dot and the number say, for a tooltip and a screen reader:
    "checks: 9 of 22 running, in 2 of 3 pull requests". */
export function checksWords({ counts, known, of }: KnownChecks): string {
  const words = `checks: ${checksLabel(counts).replace(/^checks /, '')}`
  if (of === 1) return words
  return `${words}, in ${known === of ? `all ${of}` : `${known} of ${of}`} pull requests`
}

/** The dot with the short form of the counts behind it, or the dot alone.
    Say `checksWords` beside it: this is for the eye only. */
export function ChecksMark({
  counts,
  dotOnly = false,
  shortClassName,
}: {
  counts: CheckCounts
  dotOnly?: boolean
  /** For a place that hides the number when it gets narrow. */
  shortClassName?: string
}) {
  const short = dotOnly ? null : checksShort(counts)
  return (
    <span aria-hidden className="inline-flex shrink-0 items-center gap-1">
      <ChecksDot state={checksState(counts)} running={counts.running > 0} />
      {short ? (
        <span className={cn('tabular-nums', shortClassName)}>{short}</span>
      ) : null}
    </span>
  )
}
