/**
 * From T3 Code (apps/web/src/components/CustomSnoozeDialog.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's dialog and fields, the browser's own date and
 * time fields instead of a calendar, no way to settings of the choices.
 */
import { type FormEvent, useEffect, useId, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogFooter } from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { Label } from '@/components/shadcn/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectValue,
} from '@/components/shadcn/select'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
  FormSelectTrigger,
} from '@/components/ui/FormDialog'
import { SegmentedControl } from '@/components/ui/ModeToggle'
import {
  type CustomSnooze,
  onCustomSnoozeRequest,
} from '@/lib/custom-snooze-request'
import {
  type CustomSnoozeInput,
  localSnoozeDate,
  localSnoozeTime,
  resolveCustomSnooze,
  type SnoozeUnit,
} from '@/lib/snooze-times'

const HOUR_MS = 3_600_000
const UNITS: Record<SnoozeUnit, string> = {
  minutes: 'Minutes',
  hours: 'Hours',
  days: 'Days',
}

/** Draws the dialog whenever a time of one's own is asked for. */
export function CustomSnoozeDialogHost() {
  const [asked, setAsked] = useState<{
    key: number
    open: boolean
    answer: (custom: CustomSnooze | null) => void
  } | null>(null)
  const pending = useRef<((custom: CustomSnooze | null) => void) | null>(null)
  useEffect(() => {
    const off = onCustomSnoozeRequest((answer) => {
      // A second one calls the first off.
      pending.current?.(null)
      pending.current = answer
      setAsked((last) => ({ key: (last?.key ?? 0) + 1, open: true, answer }))
    })
    return () => {
      off()
      pending.current?.(null)
      pending.current = null
    }
  }, [])
  if (!asked) return null
  return (
    <CustomSnoozeDialog
      key={asked.key}
      open={asked.open}
      onDone={(custom) => {
        pending.current = null
        setAsked({ ...asked, open: false })
        asked.answer(custom)
      }}
    />
  )
}

export function CustomSnoozeDialog({
  open,
  onDone,
}: {
  open: boolean
  onDone: (custom: CustomSnooze | null) => void
}) {
  const id = useId()
  const [initial] = useState(() => {
    const now = Date.now()
    return { today: new Date(now), inAnHour: new Date(now + HOUR_MS) }
  })
  const [mode, setMode] = useState<CustomSnoozeInput['mode']>('date')
  const [date, setDate] = useState(() => localSnoozeDate(initial.inAnHour))
  const [time, setTime] = useState(() => localSnoozeTime(initial.inAnHour))
  const [amount, setAmount] = useState('2')
  const [unit, setUnit] = useState<SnoozeUnit>('hours')
  const [error, setError] = useState<string | null>(null)
  /* Enter in a field presses the button too, without a pointer. */
  const keyboard = useRef(false)

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const input: CustomSnoozeInput =
      mode === 'date' ? { mode, date, time } : { mode, amount, unit }
    const until = resolveCustomSnooze(input, new Date())
    if (until !== null) return onDone({ until, keyboard: keyboard.current })
    setError(
      mode === 'date'
        ? 'Choose a valid date and time in the future.'
        : 'Enter a positive duration.',
    )
  }
  const errorId = error ? `${id}-error` : undefined
  const field = { 'aria-describedby': errorId, 'aria-invalid': !!error }
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) onDone(null)
      }}
    >
      <FormDialogContent className="w-[min(25rem,calc(100vw-1.5rem))] [--dialog-max-width:25rem]">
        {/* The browser's own bubbles would say it in other words. */}
        <form noValidate onSubmit={submit}>
          <div className="flex flex-col gap-4 px-6 pt-6 pb-5">
            <div className="flex flex-col gap-1.5 pr-8">
              <FormDialogTitle>Custom snooze</FormDialogTitle>
              <FormDialogDescription>
                Choose when the chat comes back to the list.
              </FormDialogDescription>
            </div>
            <SegmentedControl
              aria-label="Schedule type"
              variant="radio"
              value={mode}
              onChange={(next) => {
                setMode(next)
                setError(null)
              }}
              options={[
                { value: 'date', label: 'Date and time' },
                { value: 'duration', label: 'Duration' },
              ]}
              className="w-full"
              itemClassName="flex-1"
            />
            {mode === 'date' ? (
              <div className="flex flex-wrap gap-3">
                <div className="flex min-w-36 flex-1 flex-col gap-2">
                  <Label htmlFor={`${id}-date`}>Date</Label>
                  <Input
                    {...field}
                    id={`${id}-date`}
                    type="date"
                    min={localSnoozeDate(initial.today)}
                    value={date}
                    onChange={(event) => {
                      setDate(event.target.value)
                      setError(null)
                    }}
                  />
                </div>
                <div className="flex min-w-28 flex-1 flex-col gap-2">
                  <Label htmlFor={`${id}-time`}>Time</Label>
                  <Input
                    {...field}
                    id={`${id}-time`}
                    type="time"
                    value={time}
                    onChange={(event) => {
                      setTime(event.target.value)
                      setError(null)
                    }}
                  />
                </div>
              </div>
            ) : (
              <div className="flex flex-wrap gap-3">
                <div className="flex min-w-28 flex-1 flex-col gap-2">
                  <Label htmlFor={`${id}-amount`}>Snooze for</Label>
                  <Input
                    {...field}
                    id={`${id}-amount`}
                    inputMode="decimal"
                    value={amount}
                    onChange={(event) => {
                      setAmount(event.target.value)
                      setError(null)
                    }}
                  />
                </div>
                <div className="flex min-w-28 flex-1 flex-col gap-2">
                  <Label htmlFor={`${id}-unit`}>Unit</Label>
                  <Select
                    value={unit}
                    items={UNITS}
                    onValueChange={(next) => {
                      if (next !== null) setUnit(next as SnoozeUnit)
                      setError(null)
                    }}
                  >
                    <FormSelectTrigger id={`${id}-unit`} className="w-full">
                      <SelectValue />
                    </FormSelectTrigger>
                    <SelectContent>
                      {Object.entries(UNITS).map(([value, label]) => (
                        <SelectItem key={value} value={value}>
                          {label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
              </div>
            )}
            {error ? (
              <p id={errorId} role="alert" className="text-sm text-destructive">
                {error}
              </p>
            ) : null}
          </div>
          <DialogFooter className="m-0">
            <Button
              type="button"
              size="lg"
              variant="secondary"
              onClick={() => onDone(null)}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              size="lg"
              onClick={(event) => {
                keyboard.current = event.detail === 0
              }}
            >
              Snooze
            </Button>
          </DialogFooter>
        </form>
      </FormDialogContent>
    </Dialog>
  )
}
