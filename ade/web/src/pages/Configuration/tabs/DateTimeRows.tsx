import {
  type DateTimePreferences,
  formatDateTime,
} from '@iii-dev/console-ui/format'
import { type Msg, msg, useGT, useMessages } from 'gt-react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { useFormatField, useSaveFormat } from '@/hooks/use-console-date-time'
import { useShownLanguage } from '@/i18n/language'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

type Field = keyof DateTimePreferences
const choices: {
  [K in Field]: { value: DateTimePreferences[K]; label: string | Msg }[]
} = {
  date: [
    { value: 'system', label: msg({ context: 'follow the device' })`System` },
    { value: 'dmy-dot', label: '23.12.2026' },
    { value: 'dmy', label: '23/12/2026' },
    { value: 'mdy', label: '12/23/2026' },
    { value: 'ymd', label: '2026-12-23' },
  ],
  clock: [
    { value: 'system', label: msg({ context: 'follow the device' })`System` },
    { value: '12h', label: msg('12-hour') },
    { value: '24h', label: msg('24-hour') },
  ],
}

const example = new Date(2026, 11, 23, 14, 46)

export function DateTimeRows() {
  const { data: date } = useFormatField('date')
  const { data: clock } = useFormatField('clock')
  const preview = formatDateTime(
    example,
    { time: { timeStyle: 'short' }, date: { dateStyle: 'short' } },
    { date: date ?? 'system', clock: clock ?? 'system' },
  )
  return (
    <>
      <FormatRow field="date" value={date} />
      <FormatRow field="clock" value={clock} preview={preview} />
    </>
  )
}

function FormatRow<K extends Field>({
  field,
  value,
  preview,
}: {
  field: K
  value: DateTimePreferences[K] | undefined
  preview?: string
}) {
  const save = useSaveFormat(field)
  const gt = useGT()
  const m = useMessages()
  const language = useShownLanguage()
  const label = field === 'date' ? gt`Date format` : gt`Time format`
  const items = choices[field].map((item) => ({
    value: item.value,
    label: m(item.label),
  }))
  return (
    <SettingsRow
      id={GENERAL_ANCHOR[field]}
      label={label}
      description={
        save.isError ? (
          <span role="alert">{gt`Couldn’t save the format. Try again.`}</span>
        ) : field === 'date' ? (
          gt`Applies to everyone on this engine. System keeps each view’s default.`
        ) : (
          <span aria-live="polite">{preview}</span>
        )
      }
      control={
        <Select<DateTimePreferences[K]>
          items={items}
          disabled={!value}
          value={value ?? 'system'}
          onValueChange={(next) => {
            if (next && value) save.mutate(next)
          }}
        >
          <SelectTrigger aria-label={label} className="min-w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end" lang={language}>
            {items.map((item) => (
              <SelectItem key={item.value} value={item.value}>
                {item.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  )
}
