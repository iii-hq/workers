import { useState } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { errText } from '@/lib/errors'
import { CARRY_ON_DESCRIPTION, CARRY_ON_TITLE } from '@/lib/limit-wait-words'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/**
 * Settings › Chat › "Carry on after a usage limit": the setting of the
 * harness, for every device. Renders only where the harness has it.
 */
export function CarryOnRow() {
  const { carryOn, setCarryOn } = useChatSettings()
  const [error, setError] = useState<string | null>(null)
  if (carryOn === null) return null
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.carryOn}
      label={CARRY_ON_TITLE}
      description={error ?? CARRY_ON_DESCRIPTION}
      control={
        <Switch
          aria-label={CARRY_ON_TITLE}
          checked={carryOn}
          onCheckedChange={(checked) => {
            setError(null)
            setCarryOn(checked === true).catch((err: unknown) =>
              setError(`Not saved: ${errText(err)}`),
            )
          }}
        />
      }
    />
  )
}
