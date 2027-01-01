import { useState } from 'react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { useChatSettings } from '@/hooks/use-chat-settings'
import {
  AFTER_RESTART_DESCRIPTION,
  AFTER_RESTART_TITLE,
} from '@/lib/after-restart'
import { errText } from '@/lib/errors'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

type Choice = keyof typeof AFTER_RESTART_DESCRIPTION

const OPTIONS: { value: Choice; label: string }[] = [
  { value: 'wait', label: 'Wait for me' },
  { value: 'goOn', label: 'Go on' },
]

/**
 * Chat › Queue after a restart: the setting of the harness, for every device.
 * Renders only where the harness has it.
 */
export function AfterRestartRow() {
  const { goOnAfterRestart, setGoOnAfterRestart } = useChatSettings()
  const [error, setError] = useState<string | null>(null)
  if (goOnAfterRestart === null) return null
  const choice: Choice = goOnAfterRestart ? 'goOn' : 'wait'
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.afterRestart}
      label={AFTER_RESTART_TITLE}
      description={error ?? AFTER_RESTART_DESCRIPTION[choice]}
      control={
        <Select
          value={choice}
          onValueChange={(value) => {
            setError(null)
            setGoOnAfterRestart(value === 'goOn').catch((err: unknown) =>
              setError(`Not saved: ${errText(err)}`),
            )
          }}
          items={OPTIONS}
        >
          <SelectTrigger aria-label={AFTER_RESTART_TITLE} className="min-w-40">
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
