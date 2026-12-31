import type { ChoiceValue } from '@/lib/kept-choice'
import { isPersonalConfiguration } from '@/lib/personal/personal-setting'
import {
  getConfiguration,
  getConfigurationSchema,
  setConfiguration,
} from '@/pages/Configuration/tabs/WorkersTab/api'

/** The entries that say which look of a part is drawn (parts.rs). */
export const partEntries = {
  style: 'console-style',
  chatList: 'console-chat-list',
  colorsLight: 'console-colors-light',
  colorsDark: 'console-colors-dark',
} as const

export function isPartConfiguration(entry: { id: string; metadata?: unknown }) {
  return (
    Object.values<string>(partEntries).includes(entry.id) &&
    entry.metadata !== null &&
    typeof entry.metadata === 'object' &&
    'iii_console' in entry.metadata &&
    entry.metadata.iii_console === 'part'
  )
}

async function checkEntry(id: string) {
  const entry = await getConfigurationSchema(id)
  if (
    entry.id !== id ||
    !(isPartConfiguration(entry) || isPersonalConfiguration(entry))
  )
    throw new Error(`The entry ${id} belongs to another worker.`)
}

/** `ade:NAME`, `WORKER/ID`, or `saved:ID` for one a person or an agent made
 *  here; anything else counts as nothing chosen. */
export function readPartChoice(value: unknown): string | null {
  return typeof value === 'string' &&
    value.length <= 200 &&
    /^(saved:[a-z0-9]|(ade:|[^\s/:]+\/)[a-z])[a-z0-9-]*$/.test(value)
    ? value
    : null
}

/** What the engine has. Whoever asked checks it: a part and a personal setting
 *  each know what they can be. */
export async function loadChoice(id: string): Promise<unknown> {
  await checkEntry(id)
  return (await getConfiguration(id)) ?? null
}

export async function storeChoice(
  id: string,
  value: ChoiceValue | null,
): Promise<void> {
  await checkEntry(id)
  await setConfiguration({ id, value })
}
