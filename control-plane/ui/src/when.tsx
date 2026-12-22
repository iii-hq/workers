/** "Every day at 06:00" (review 2.4): two pickers and the next seven days, a dot on each run. */

import { type Host, Input, Select, StatusPanel } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useDebounce } from '@iii-dev/console-ui/hooks'
import { useEffect, useState } from 'react'
import { EVERY_DAYS, type Every, expressionOf, weekOf } from './schedules-model'

/** The browser's: the clock the person reads every time on. */
export const viewerZone = (): string => Intl.DateTimeFormat().resolvedOptions().timeZone

export function EveryPicker({ every, onEvery, disabled }: { every: Every; onEvery: (every: Every) => void; disabled?: boolean }) {
  return (
    <span className="cp-ev">
      <Select aria-label="Which day" className="cp-ev-day" value={every.day} options={EVERY_DAYS} disabled={disabled} onChange={(day) => onEvery({ ...every, day: day as Every['day'] })} />
      <span className="cp-ui-faint">at</span>
      <Input type="time" aria-label="At what time" className="cp-ev-time" value={every.time} disabled={disabled} onChange={(time) => onEvery({ ...every, time })} />
    </span>
  )
}

/** The next seven days, from the cron worker itself, so a clock change is right; and why it cannot be scheduled. */
export function NextDays({ host, every }: { host: Host; every: Every }) {
  const expression = useDebounce(expressionOf(every), 150)
  const [answer, setAnswer] = useState<{ fires: number[]; at: number } | { error: string } | null>(null)
  useEffect(() => {
    if (!expression) return setAnswer(null)
    let stale = false
    const at = Date.now()
    host.iii
      .call<{ fires: number[] }>('cron::schedules::preview', { expression, timezone: viewerZone(), count: 7 })
      .then((r) => !stale && setAnswer({ fires: r.fires, at }))
      .catch((cause) => !stale && setAnswer({ error: errorCode(cause) === 'function_not_found' ? 'The cron worker is not on this engine. Add it to run work on a schedule.' : errorMessage(cause) }))
    return () => {
      stale = true
    }
  }, [host, expression])
  if (answer && 'error' in answer) return <StatusPanel variant="alert" role="alert" headline="Can't schedule it now" detail={answer.error} />
  const days = answer ? weekOf(answer.fires, answer.at) : Array.from({ length: 7 }, () => null)
  return (
    <div className="cp-wkd" role="img" aria-label={answer ? `Runs on ${days.filter((d) => d?.runs).map((d) => d?.day).join(', ')}` : 'Working out the next days'}>
      {days.map((d, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: a day is its place
        <span key={i} className={d?.next ? 'is-next' : ''}>
          {d?.day ?? ' '}
          <i className={d?.runs ? '' : 'is-none'} />
        </span>
      ))}
    </div>
  )
}
