/**
 * Whether a chain entry's provider settings still belong to its model after
 * the model was edited. Settings are provider-specific, so they follow the
 * provider the router would send the entry to, resolved the way
 * `router::speak` resolves it (llm-router `resolve_speech_target`): a
 * `provider::model` id names its provider, a bare id goes to the one
 * provider whose catalog lists it, and several owners or none leave it
 * unknown. Unknown never guesses: the editor asks, and the answer holds for
 * the model it was given for.
 */

import type { ChainEntry } from './speech-settings'
import type { RouterSpeechModel } from './types'

/** What saving does with an entry's provider settings. */
export type SettingsFate =
  /** The entry carries none. */
  | 'none'
  /** Same model, or the same provider serves the new one. */
  | 'keep'
  /** Another provider serves the new model. */
  | 'drop'
  /** The old or new provider cannot be told from the router's models. */
  | 'unresolved'

/**
 * The provider the router sends `model` to, or `null` when the listed models
 * do not settle it: a bare id nobody lists, several providers list, or the
 * list has not loaded.
 */
export function modelProvider(model: string, models: readonly RouterSpeechModel[] | null): string | null {
  const trimmed = model.trim()
  const at = trimmed.indexOf('::')
  if (at > 0 && at + 2 < trimmed.length) {
    const prefix = trimmed.slice(0, at)
    // A registered provider can have no TTS rows. In that case the router
    // splits the prefix even when another provider lists the entire id.
    if (!models) return null
    if (models.some((m) => m.provider === prefix)) return prefix
    return models.some((m) => m.id === trimmed) ? null : prefix
  }
  if (!trimmed || !models) return null
  const owners = new Set(models.filter((m) => m.id === trimmed).map((m) => m.provider))
  return owners.size === 1 ? [...owners][0] : null
}

/** The person's answer for an unresolved entry, tied to the model it was given for. */
export interface SettingsChoice {
  model: string
  keep: boolean
}

export function settingsFate(
  entry: ChainEntry,
  original: ChainEntry | undefined,
  models: readonly RouterSpeechModel[] | null,
  choice?: SettingsChoice,
): SettingsFate {
  if (!entry.settings || Object.keys(entry.settings).length === 0) return 'none'
  if (!original || entry.model.trim() === original.model.trim()) return 'keep'
  const from = modelProvider(original.model, models)
  const to = modelProvider(entry.model, models)
  if (from !== null && to !== null) return from === to ? 'keep' : 'drop'
  if (choice && choice.model.trim() === entry.model.trim()) return choice.keep ? 'keep' : 'drop'
  return 'unresolved'
}
