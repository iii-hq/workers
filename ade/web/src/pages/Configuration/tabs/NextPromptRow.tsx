import { useState } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { setChatSettings } from '@/lib/backend/projects'
import { errText } from '@/lib/errors'
import {
  NEXT_PROMPT_DESCRIPTION,
  NEXT_PROMPT_TITLE,
  parseNextPromptSetting,
} from '@/lib/next-prompt'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** Settings › Chat › "Suggest the next prompt", on a harness that has it. */
export function NextPromptRow() {
  const { settings } = useChatSettings()
  const on = parseNextPromptSetting(settings)
  // What was just picked, until the harness announces it to every page.
  const [picked, setPicked] = useState<boolean | null>(null)
  const [error, setError] = useState<string | null>(null)
  if (picked !== null && picked === on) setPicked(null)
  if (on === null) return null
  const change = async (next: boolean) => {
    setPicked(next)
    setError(null)
    try {
      await setChatSettings({ next_prompt: { enabled: next } })
    } catch (err) {
      setError(errText(err))
      setPicked(null)
    }
  }
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.nextPrompt}
      label={NEXT_PROMPT_TITLE}
      description={error ?? NEXT_PROMPT_DESCRIPTION}
      control={
        <Switch
          checked={picked ?? on}
          onCheckedChange={(next) => void change(next)}
          aria-label={NEXT_PROMPT_TITLE}
        />
      }
    />
  )
}
