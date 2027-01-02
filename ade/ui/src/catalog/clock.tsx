/**
 * Text that moves with the clock. The page is compiled by the React Compiler,
 * which keeps what was drawn, so none of it may be read while drawing
 * (see `useLive`).
 */

import { formatDateTime, formatRelative } from '@iii-dev/console-ui/format'
import { LiveText, useLive } from '@iii-dev/console-ui/hooks'
import { nextCronRun, untilLabel } from './cron'

/** These texts count seconds. */
const EVERY_MS = 5000

/** "3s ago"; the shared clock decides the unit. */
export function useAgo(atMs: number): string {
  return useLive(() => {
    const relative = formatRelative(atMs)
    return relative === 'just now' ? relative : `${relative} ago`
  }, EVERY_MS)
}

export function Ago({ atMs }: { atMs: number }) {
  return useAgo(atMs)
}

/** `14:03:07`, following the clock setting. */
export function ClockTime({ ms }: { ms: number }) {
  return <LiveText read={() => formatDateTime(ms, { date: false, time: { hour12: false } })} />
}

/** Whether `nextCronRun` can tell when this runs; that depends on the expression alone. */
export function hasNextRun(expression: string): boolean {
  return nextCronRun(expression, new Date(0)) !== null
}

/** "in 4 min" until the first of `expressions` runs, with the time of day if asked. */
export function NextRun({ expressions, withTime = false }: { expressions: readonly string[]; withTime?: boolean }) {
  return (
    <LiveText
      everyMs={EVERY_MS}
      read={() => {
        const now = new Date()
        const [next] = expressions
          .map((expression) => nextCronRun(expression, now))
          .filter((run): run is Date => run !== null)
          .sort((a, b) => a.getTime() - b.getTime())
        if (!next) return ''
        return withTime ? `${untilLabel(next, now)} · ${formatDateTime(next, { date: false })}` : untilLabel(next, now)
      }}
    />
  )
}
