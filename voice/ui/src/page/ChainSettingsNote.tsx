/**
 * What saving does with one chain entry's provider settings, and the choice
 * the editor asks for when the router's models cannot tell the provider.
 */

import { ShadcnButton } from '@iii-dev/console-ui'
import type { SettingsFate } from '../lib/provider-settings'

export function ChainSettingsNote({
  disabled,
  fate,
  names,
  onChoose,
}: {
  disabled: boolean
  fate: SettingsFate
  /** The entry's provider setting names. */
  names: readonly string[]
  onChoose: (keep: boolean) => void
}) {
  const count = `${names.length} provider setting${names.length === 1 ? '' : 's'}`
  if (fate === 'keep')
    return (
      <span className="voice-row-hint voice-chain-note">
        Keeps {count}: <span className="voice-mono">{names.join(', ')}</span>
      </span>
    )
  if (fate === 'drop')
    return (
      <span className="voice-row-hint voice-chain-note">Another provider: its {count} will be dropped on save.</span>
    )
  if (fate === 'unresolved')
    return (
      <span className="voice-row-hint voice-chain-note">
        The router's models cannot tell whether this model has the provider its {count} (
        <span className="voice-mono">{names.join(', ')}</span>) were made for. Name the provider as provider::model, or
        say what to do:{' '}
        <ShadcnButton disabled={disabled} variant="ghost" size="sm" onClick={() => onChoose(true)}>
          Keep them
        </ShadcnButton>
        <ShadcnButton disabled={disabled} variant="ghost" size="sm" onClick={() => onChoose(false)}>
          Drop them
        </ShadcnButton>
      </span>
    )
  return null
}
