import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  type FileLinkTarget,
  saveFileLinkTarget,
  useFileLinkTarget,
} from '@/lib/file-link-target'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const OPTIONS: { value: FileLinkTarget; label: string }[] = [
  { value: 'panel', label: 'Panel beside the chat' },
  { value: 'window', label: 'Window over the chat' },
]

/** Settings › Chat › "Open file links in". */
export function FileLinksRow() {
  const target = useFileLinkTarget()
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.fileLinks}
      label="Open file links in"
      description="Where a file link in a message or in the message box opens."
      control={
        <Select<FileLinkTarget>
          items={OPTIONS}
          value={target}
          onValueChange={(next) => {
            if (next) saveFileLinkTarget(next)
          }}
        >
          <SelectTrigger aria-label="Open file links in" className="min-w-40">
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
