import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  type ScreenReaderLevel,
  saveScreenReaderLevel,
  useScreenReaderLevel,
} from '@/lib/screen-reader-level'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const OPTIONS: { value: ScreenReaderLevel; label: string; says: string }[] = [
  {
    value: 'status',
    label: 'Status',
    says: 'Says when an agent starts, needs you, finishes, fails or is stopped.',
  },
  {
    value: 'messages',
    label: 'Status and messages',
    says: 'Also reads what the agent writes before its last message.',
  },
  {
    value: 'everything',
    label: 'Everything',
    says: 'Also reads what the agent writes on the way, and each step it takes.',
  },
]

/** Settings › Chat › "Screen reader announcements", per browser. */
export function ScreenReaderRow() {
  const level = useScreenReaderLevel()
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.screenReader}
      label="Screen reader announcements"
      description={OPTIONS.find((option) => option.value === level)?.says}
      control={
        <Select
          value={level}
          onValueChange={(value) =>
            saveScreenReaderLevel(value as ScreenReaderLevel)
          }
          items={OPTIONS}
        >
          <SelectTrigger
            aria-label="Screen reader announcements"
            className="min-w-52"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            {OPTIONS.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  )
}
