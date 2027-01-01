import { useState } from 'react'
import { Input } from '@/components/shadcn/input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { Switch } from '@/components/shadcn/switch'
import { errText } from '@/lib/errors'
import {
  isTimeOfDay,
  PHONE_LABELS,
  type PhoneChoice,
  type PhoneNotices,
  type QuietHours,
  timeZone,
} from '@/lib/notices/phone'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const CHOICES = Object.entries(PHONE_LABELS).map(([value, label]) => ({
  value: value as PhoneChoice,
  label,
}))
export const NIGHT = { from: '22:00', to: '07:00' }

/** Notices on the phone, the same on every device. */
export function PhoneNoticeRows({
  notices: { phone, quiet_hours: quiet },
  save,
}: {
  notices: PhoneNotices
  save: (patch: Partial<PhoneNotices>) => Promise<void>
}) {
  const [error, setError] = useState<string | null>(null)
  const change = (patch: Partial<PhoneNotices>) => {
    setError(null)
    save(patch).catch((reason: unknown) =>
      setError(`Not saved: ${errText(reason)}`),
    )
  }
  return (
    <>
      <SettingsRow
        id={GENERAL_ANCHOR.noticesPhone}
        label="Phone"
        description={
          error ? (
            <span role="alert">{error}</span>
          ) : (
            'When you are at none of your devices, or don’t react. Applies to all of them.'
          )
        }
        control={
          <Select
            value={phone}
            onValueChange={(value) => {
              if (value) change({ phone: value })
            }}
            items={CHOICES}
          >
            <SelectTrigger aria-label="Phone" className="min-w-40">
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="end">
              {CHOICES.map(({ value, label }) => (
                <SelectItem key={value} value={value}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        }
      />
      {phone === 'off' ? null : (
        <SettingsRow
          id={GENERAL_ANCHOR.noticesQuietHours}
          label="Quiet hours"
          description="Only what needs you reaches your phone."
          control={
            <span className="flex items-center gap-2 text-sm">
              {quiet ? (
                <QuietTimes
                  quiet={quiet}
                  save={(next) => change({ quiet_hours: next })}
                />
              ) : null}
              <Switch
                aria-label="Quiet hours"
                checked={quiet !== null}
                onCheckedChange={(on) =>
                  change({
                    quiet_hours: on
                      ? { ...NIGHT, time_zone: timeZone() }
                      : null,
                  })
                }
              />
            </span>
          }
        />
      )}
    </>
  )
}

export function QuietTimes({
  quiet,
  save,
  readOnly,
  label = 'Quiet',
}: {
  readOnly?: boolean
  label?: string
  quiet: QuietHours
  save: (next: QuietHours) => void
}) {
  /** What is being typed; the rest is as it was saved, here or elsewhere. */
  const [typed, setTyped] = useState<{ from?: string; to?: string }>({})
  const { from, to } = { ...quiet, ...typed }
  // Once a field is left, not with every digit on the way.
  const done = () => {
    setTyped({})
    if (!isTimeOfDay(from) || !isTimeOfDay(to)) return
    if (from !== quiet.from || to !== quiet.to)
      save({ from, to, time_zone: timeZone() })
  }
  return (
    <>
      <Input
        type="time"
        aria-label={`${label} from`}
        readOnly={readOnly}
        className="w-28"
        value={from}
        onChange={(event) => setTyped({ from: event.target.value })}
        onBlur={done}
      />
      <span className="text-muted-foreground">to</span>
      <Input
        type="time"
        aria-label={`${label} until`}
        readOnly={readOnly}
        className="w-28"
        value={to}
        onChange={(event) => setTyped({ to: event.target.value })}
        onBlur={done}
      />
    </>
  )
}
