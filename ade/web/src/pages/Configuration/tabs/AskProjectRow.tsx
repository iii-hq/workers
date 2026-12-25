import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { useNewChatProject } from '@/hooks/use-new-chat-project'
import type { NewChatProject } from '@/lib/ask-project'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const OPTIONS: { value: NewChatProject; label: string }[] = [
  { value: 'ask', label: 'When there are several' },
  { value: 'last', label: 'Never, use the last project' },
]

/** Settings › Workspace: whether a new chat asks which project it is for. */
export function AskProjectRow() {
  const setting = useNewChatProject()
  if (!setting.available) return null
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.askProject}
      label="Ask which project"
      description={
        setting.failed ? (
          <span role="alert">Not saved. Try again.</span>
        ) : (
          'Whether a new chat asks which project it is for. Holds in every browser.'
        )
      }
      control={
        <Select
          value={setting.value}
          onValueChange={(value) => setting.save(value as NewChatProject)}
          items={OPTIONS}
        >
          <SelectTrigger aria-label="Ask which project" className="min-w-40">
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
