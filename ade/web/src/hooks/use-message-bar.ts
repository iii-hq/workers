import { useState } from 'react'
import {
  isMessageBarConfiguration,
  MESSAGE_BAR_ENTRY,
  type MessageBar,
  parseMessageBar,
  rememberedMessageBar,
  rememberMessageBar,
  unsavedMessageBar,
} from '@/lib/message-bar'
import {
  getConfiguration,
  getConfigurationSchema,
  setConfiguration,
} from '@/pages/Configuration/tabs/WorkersTab/api'
import { useConfigurationChanges } from './use-configuration-changes'

async function load(): Promise<MessageBar> {
  const entry = await getConfigurationSchema(MESSAGE_BAR_ENTRY)
  if (entry.id !== MESSAGE_BAR_ENTRY || !isMessageBarConfiguration(entry))
    throw new Error(`The entry ${MESSAGE_BAR_ENTRY} belongs to another worker.`)
  return parseMessageBar(await getConfiguration(MESSAGE_BAR_ENTRY))
}

/**
 * Takes over what the engine has, and gives it what was changed here. Each
 * button on its own, so that another device's change to another one stays.
 */
async function sync(): Promise<void> {
  const theirs = await load()
  const changes = unsavedMessageBar()
  const bar = { ...theirs, ...changes }
  if (Object.keys(changes).length > 0)
    await setConfiguration({ id: MESSAGE_BAR_ENTRY, value: bar })
  // What was changed meanwhile goes with the next one.
  const later = Object.fromEntries(
    Object.entries(unsavedMessageBar()).filter(
      ([id, inBar]) => changes[id] !== inBar,
    ),
  )
  rememberMessageBar({ ...bar, ...later }, later)
}

/** One after the other: each reads what the one before it stored. */
let last: Promise<void> = Promise.resolve()
const syncNext = (): Promise<void> => {
  last = last.catch(() => undefined).then(sync)
  return last
}

/** Shows at once; other browsers follow once the engine has it. */
export function setInBar(id: string, inBar: boolean): Promise<void> {
  rememberMessageBar(
    { ...rememberedMessageBar(), [id]: inBar },
    { ...unsavedMessageBar(), [id]: inBar },
  )
  return syncNext()
}

/** For the places that offer the choice: whether it reached the engine. */
export function useSetInBar() {
  const [failed, setFailed] = useState(false)
  const set = (id: string, inBar: boolean) => {
    setFailed(false)
    setInBar(id, inBar).catch(() => setFailed(true))
  }
  return { set, failed }
}

// An older engine has no such entry: the choice stays this browser's.
const refresh = () => void syncNext().catch(() => undefined)

/** Once on the page: what was chosen in another browser arrives here. */
export function MessageBarSync() {
  useConfigurationChanges(MESSAGE_BAR_ENTRY, refresh)
  return null
}
