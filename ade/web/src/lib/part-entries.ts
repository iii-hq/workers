import {
  getConfiguration,
  getConfigurationSchema,
  setConfiguration,
} from '@/pages/Configuration/tabs/WorkersTab/api'

/** The picker preferences registered in parts.rs. */
export const partEntries = {
  modelPicker: 'console-model-picker',
  effortDisplay: 'console-effort-display',
  hiddenModels: 'console-hidden-models',
} as const

export function isPartConfiguration(entry: { id: string; metadata?: unknown }) {
  return (
    entry.metadata !== null &&
    typeof entry.metadata === 'object' &&
    'iii_console' in entry.metadata &&
    ((entry.id === partEntries.modelPicker &&
      entry.metadata.iii_console === 'part') ||
      (entry.id === partEntries.effortDisplay &&
        entry.metadata.iii_console === 'effort-display') ||
      (entry.id === partEntries.hiddenModels &&
        entry.metadata.iii_console === 'hidden-models'))
  )
}

export async function checkEntry(id: string) {
  const entry = await getConfigurationSchema(id)
  if (entry.id !== id || !isPartConfiguration(entry))
    throw new Error(`The entry ${id} belongs to another worker.`)
}

/** `ade:NAME` or `WORKER/ID`; anything else counts as nothing chosen. */
export function readPartChoice(value: unknown): string | null {
  return typeof value === 'string' &&
    value.length <= 200 &&
    /^(ade:|[^\s/:]+\/)[a-z][a-z0-9-]*$/.test(value)
    ? value
    : null
}

export async function loadPartChoice(id: string): Promise<string | null> {
  await checkEntry(id)
  return readPartChoice(await getConfiguration(id))
}

export async function storePartChoice(
  id: string,
  value: string,
): Promise<void> {
  await checkEntry(id)
  await setConfiguration({ id, value })
}
