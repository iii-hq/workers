/** Choosing a moment: the usual ones in a menu, any other in a dialog. Which they are, the worker says. */

import { DropdownMenuItem, DropdownMenuSeparator, Input } from '@iii-dev/console-ui'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { Calendar, CalendarClock, Clock } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import type { Choices, Moment, Purpose } from './api'
import { twelveHours } from './clock'
import { Field, Foot, FormDialog, useSubmit } from './form'
import { useScreen } from './screen'

/** Where the person is, and how they read the time: as they chose for the whole console, else as the browser does. */
export function usePlace() {
  const { clock } = useDateTimeFormat()
  const { timeZone, hour12 } = Intl.DateTimeFormat(undefined, {
    hour: 'numeric',
  }).resolvedOptions()
  return { zone: timeZone, hour12: twelveHours(clock, hour12) }
}

export function useChoices(purpose: Purpose): Choices | null {
  const { model } = useScreen()
  const { zone, hour12 } = usePlace()
  const [choices, setChoices] = useState<Choices | null>(null)
  useEffect(() => {
    let here = true
    void model
      .call<Choices>('when::choices', { purpose, zone, hour12 })
      .then((found) => here && setChoices(found))
      .catch(() => {})
    return () => {
      here = false
    }
  }, [model, purpose, zone, hour12])
  return choices
}

/** The entries of a menu. "Pick a time…" is always there; its dialog is the caller's, for a menu closes. */
export function WhenItems({
  purpose,
  onChoose,
  onPick,
  icons,
}: {
  purpose: Purpose
  /** Where they are all there is in the menu. */
  icons?: boolean
  /** Null: never, as in "Don't clear". */
  onChoose: (moment: Moment | null) => void
  onPick: () => void
}) {
  const found = useChoices(purpose)
  return (
    <>
      {found?.choices.map((c) => (
        <DropdownMenuItem key={c.label} onClick={() => onChoose(c.moment)}>
          {icons ? <Clock size={18} /> : null} {c.label}
        </DropdownMenuItem>
      ))}
      {icons ? null : <DropdownMenuSeparator />}
      <DropdownMenuItem onClick={onPick}>{icons ? <CalendarClock size={18} /> : null} Pick a time…</DropdownMenuItem>
    </>
  )
}

/** The browser's own field for a day or a time, with the set's icon. */
export function Part({
  id,
  type,
  value,
  min,
  onChange,
  onBlur,
}: {
  id: string
  type: 'date' | 'time'
  value: string
  min?: string
  onChange: (value: string) => void
  onBlur?: () => void
}) {
  const Icon = type === 'date' ? Calendar : Clock
  return (
    <div className="tc-when__field">
      <Input id={id} min={min} onBlur={onBlur} onChange={onChange} required type={type} value={value} />
      <Icon aria-hidden size={16} />
    </div>
  )
}

export function PickTime({
  title,
  button,
  busyButton,
  says,
  note,
  purpose,
  from,
  onChoose,
  onClose,
}: {
  title: string
  button: string
  busyButton: string
  /** The line under the fields: `Goes out ${words}.` */
  says: (words: string) => string
  note?: string
  purpose: Purpose
  /** The moment that is changed. Without one it begins at tomorrow, 9:00. */
  from?: number | null
  onChoose: (moment: Moment) => Promise<unknown>
  onClose: () => void
}) {
  const { model } = useScreen()
  const { zone, hour12 } = usePlace()
  const found = useChoices(purpose)
  const [typed, setTyped] = useState<{ day: string; time: string } | null>(() => {
    if (!from) return null
    // Swedish writes a date as the field does: 2027-01-14 08:30.
    const [day, time] = new Date(from).toLocaleString('sv-SE', { dateStyle: 'short', timeStyle: 'short' }).split(' ')
    return { day, time }
  })
  const [read, setRead] = useState<(Moment & { passed: boolean }) | null>(null)
  const start = found?.start.local.split('T')
  const day = typed?.day ?? start?.[0] ?? ''
  const time = typed?.time ?? start?.[1] ?? ''
  const local = day && time ? `${day}T${time}` : ''
  useEffect(() => {
    let here = true
    setRead(null)
    if (local)
      void model
        .call<Moment & { passed: boolean }>('when::read', {
          local,
          zone,
          hour12,
        })
        .then((moment) => here && setRead(moment))
        .catch(() => {})
    return () => {
      here = false
    }
  }, [model, local, zone, hour12])
  const { busy, error, submit } = useSubmit(onClose)
  return (
    <FormDialog
      onClose={onClose}
      onSubmit={submit(async () => {
        // The time went by while the dialog stood there.
        if (read && read.at > Date.now()) await onChoose(read)
        else throw new Error('That time has passed.')
      })}
      title={title}
    >
      <div className="tc-when">
        <Field label="Day">
          {(id) => (
            <Part
              id={id}
              min={found?.soonest.local.split('T')[0]}
              onChange={(day) => setTyped({ day, time })}
              type="date"
              value={day}
            />
          )}
        </Field>
        <Field label="Time">
          {(id) => <Part id={id} onChange={(time) => setTyped({ day, time })} type="time" value={time} />}
        </Field>
      </div>
      <p aria-live="polite" className="tc-panel__faint" data-wrong={read?.passed ? '' : undefined}>
        {read?.passed ? 'That time has passed.' : [read ? says(read.words) : '', note].join(' ').trim()}
      </p>
      <Foot
        busy={busy}
        busyLabel={busyButton}
        disabled={!read || read.passed}
        error={error}
        label={button}
        onCancel={onClose}
      />
    </FormDialog>
  )
}
