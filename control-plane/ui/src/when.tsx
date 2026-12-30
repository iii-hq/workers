/** When a schedule runs (review 2.4): "day at 06:00" as two pickers, the days to come, and a line that says it. */

import { type Host, IconButton, Input, Select, StatusPanel } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useDebounce } from '@iii-dev/console-ui/hooks'
import { type Preview, readPreview } from '@iii-workers/cron-native-ui/src/model/api'
import { X } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { type Clock, daysOf, EVERY_DAYS, EVERY_MORNING, expressionOf, type Form, pickedOf, sayForm, weekOf, whenText } from './schedules-model'

/** The browser's: the clock the person reads every time on. */
export const viewerZone = (): string => Intl.DateTimeFormat().resolvedOptions().timeZone

/** The zone in a word beside the time: "UTC", "GMT-3". */
export const zoneWord = (timezone: string, at = Date.now()): string => new Intl.DateTimeFormat('en-US', { timeZone: timezone, timeZoneName: 'short' }).formatToParts(at).find((p) => p.type === 'timeZoneName')?.value ?? timezone

/** The person's clock before the cron worker has told theirs: the offset the browser is at. */
export const browserClock = (now: number): Clock => ({ timezone: viewerZone(), now, offsets: [{ from: 0, seconds: -new Date(now).getTimezoneOffset() * 60 }] })

/** When it runs: the rule, and the zone it is read in. */
export interface When {
  form: Form
  timezone: string
}

/** `lead`: says Every itself, where no switch beside it does. */
export function EveryPicker({ when, onWhen, disabled, lead }: { when: When; onWhen: (when: When) => void; disabled?: boolean; lead?: boolean }) {
  const picked = when.timezone === viewerZone() ? pickedOf(when.form) : null
  // A line can say more than the two pickers: its words stand in their place, and × brings the pickers back.
  if (!picked)
    return (
      <span className="cp-ev">
        <b>{sayForm(when.form, when.timezone, viewerZone())}</b>
        <IconButton label="Pick a day and a time" size="sm" variant="ghost" disabled={disabled} onClick={() => onWhen({ form: EVERY_MORNING, timezone: viewerZone() })}>
          <X size={16} />
        </IconButton>
      </span>
    )
  const set = (day: string, time: string) => onWhen({ ...when, form: { kind: 'days', days: daysOf(day), times: [time] } })
  return (
    <span className="cp-ev">
      {lead && 'Every'}
      <Select aria-label="Which day" className="cp-ev-day" value={picked.day} options={EVERY_DAYS} disabled={disabled} onChange={(day) => set(day, picked.time)} />
      <span className="cp-ui-faint">at</span>
      <Input type="time" aria-label="At what time" className="cp-ev-time" value={picked.time} disabled={disabled} onChange={(time) => set(picked.day, time)} />
      <span className="cp-ui-faint" title={when.timezone}>{zoneWord(when.timezone)}</span>
    </span>
  )
}

/** When it will run, from the cron worker itself, so a clock change is right; and why it cannot be scheduled. */
export function NextDays({ host, when }: { host: Host; when: When }) {
  const written = expressionOf(when.form)
  const expression = useDebounce('expression' in written ? written.expression : null, 150)
  const { timezone } = when
  const [answer, setAnswer] = useState<{ said: Preview; at: number } | { error: string } | null>(null)
  useEffect(() => {
    if (!expression) return setAnswer(null)
    let stale = false
    const at = Date.now()
    host.iii
      .call('cron::schedules::preview', { expression, timezone, viewer_timezone: viewerZone(), count: 7 })
      .then((r) => !stale && setAnswer({ said: readPreview(r), at }))
      .catch((cause) => !stale && setAnswer({ error: errorCode(cause) === 'function_not_found' ? 'The cron worker is not on this engine. Add it to run work on a schedule.' : errorMessage(cause) }))
    return () => {
      stale = true
    }
  }, [host, expression, timezone])
  if ('error' in written) return <p className="cp-ui-meta">{written.error}</p>
  if (answer && 'error' in answer) return <StatusPanel variant="alert" role="alert" headline="Can't schedule it now" detail={answer.error} />
  if (answer && when.form.kind !== 'days') {
    const { fires, clock } = answer.said
    return <p className="cp-ui-meta">{fires.length > 0 ? `Next: ${fires.slice(0, 3).map((at) => whenText(clock, at, answer.at)).join(' · ')}` : 'It would never run: this time has passed.'}</p>
  }
  const days = answer ? weekOf(answer.said.fires, answer.said.clock, answer.at) : Array.from({ length: 7 }, () => null)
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
