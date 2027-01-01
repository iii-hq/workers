/** The day over the messages: a press goes to another one. */

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
} from '@iii-dev/console-ui'
import { Calendar } from '@iii-workers/icons'
import { useState } from 'react'
import { useWhen } from './bits'
import { Field, Foot, FormDialog } from './form'
import { daysAgo } from './order'
import { useScreen } from './screen'

/** `2027-01-14`, as the browser's field for a day has it. */
const written = (date: Date) =>
  [date.getFullYear(), date.getMonth() + 1, date.getDate()].map((n) => String(n).padStart(2, '0')).join('-')

export function DayLine({ at, conversation }: { at: number; conversation: string }) {
  const { model } = useScreen()
  const when = useWhen()
  const [picking, setPicking] = useState(false)
  const [day, setDay] = useState('')
  const go = (since: number) => void model.since(conversation, since)
  return (
    <div className="tc-day">
      <DropdownMenu>
        <DropdownMenuTrigger aria-label={`${when.day(at)}. Go to another day`}>{when.day(at)}</DropdownMenuTrigger>
        <DropdownMenuContent align="center" className="tc-menu">
          <DropdownMenuItem onSelect={() => go(daysAgo(0))}>Today</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => go(daysAgo(1))}>Yesterday</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => go(daysAgo(7))}>Last week</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => go(0)}>The beginning</DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            onSelect={() => {
              setDay(written(new Date(at)))
              // Once the menu is away: it would take the focus back.
              setTimeout(() => setPicking(true))
            }}
          >
            Pick a day…
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      {picking ? (
        <FormDialog
          onClose={() => setPicking(false)}
          onSubmit={(e) => {
            e.preventDefault()
            const [year, month, date] = day.split('-').map(Number)
            if (!date) return
            setPicking(false)
            go(new Date(year, month - 1, date).getTime())
          }}
          title="Go to a day"
        >
          <Field label="Day">
            {(id) => (
              <div className="tc-when__field">
                <Input id={id} max={written(new Date())} onChange={setDay} required type="date" value={day} />
                <Calendar aria-hidden size={16} />
              </div>
            )}
          </Field>
          <Foot
            busy={false}
            busyLabel="Go"
            disabled={!day}
            error={null}
            label="Go"
            onCancel={() => setPicking(false)}
          />
        </FormDialog>
      ) : null}
    </div>
  )
}
