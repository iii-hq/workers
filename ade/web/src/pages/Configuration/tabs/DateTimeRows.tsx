import {
  type DateTimePreferences,
  formatDateTime,
  parseDateTime,
} from '@iii-dev/console-ui/format'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  useDateTimePreferences,
  useSaveDateTime,
} from '@/hooks/use-console-date-time'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const choices = {
  date: [
    { value: 'system', label: 'System' },
    { value: 'dmy-dot', label: '23.12.2026' },
    { value: 'dmy', label: '23/12/2026' },
    { value: 'mdy', label: '12/23/2026' },
    { value: 'ymd', label: '2026-12-23' },
  ],
  clock: [
    { value: 'system', label: 'System' },
    { value: '12h', label: '12-hour' },
    { value: '24h', label: '24-hour' },
  ],
} satisfies {
  [K in keyof DateTimePreferences]: {
    value: DateTimePreferences[K]
    label: string
  }[]
}

const example = new Date(2026, 11, 23, 14, 46)

export function DateTimeRows() {
  const { data } = useDateTimePreferences()
  const save = useSaveDateTime()
  const prefs = data ?? parseDateTime(null)

  const preview = formatDateTime(
    example,
    { time: { timeStyle: 'short' }, date: { dateStyle: 'short' } },
    prefs,
  )
  return (
    <>
      {(['date', 'clock'] as const).map((field) => {
        const label = field === 'date' ? 'Date format' : 'Time format'
        const items = choices[field]
        return (
          <SettingsRow
            key={field}
            id={GENERAL_ANCHOR[field]}
            label={label}
            description={
              save.isError && save.variables?.[field] ? (
                <span role="alert">Couldn’t save the format. Try again.</span>
              ) : field === 'date' ? (
                'Applies to everyone on this engine. System keeps each view’s default.'
              ) : (
                <span aria-live="polite">{preview}</span>
              )
            }
            control={
              <Select
                items={items}
                disabled={!data}
                value={prefs[field]}
                onValueChange={(value) => {
                  if (value && data) save.mutate({ [field]: value })
                }}
              >
                <SelectTrigger aria-label={label} className="min-w-40">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="end">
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
      })}
    </>
  )
}
