import { useSyncExternalStore } from 'react'
import type { ChoiceValue, EngineChoice } from '../kept-choice'
import { loadChoice, storeChoice } from '../part-entries'
import {
  BY_AGENT_ENTRY,
  inWords,
  personalSettings,
  readListed,
  settingsInUse,
  subscribeSettings,
} from './personal-setting'

/** As the ADE worker writes it (`settings.rs`), before the change itself. */
type Changed = {
  id: string
  /** What the person had, also after several changes by agents. */
  was: ChoiceValue | null
  now: ChoiceValue | null
  session_id?: string
}

export interface AgentChange {
  id: string
  name: string
  now: string
  sessionId: string | undefined
}

/** Whoever wrote the entry: a setting and values the list has, or nothing. */
function readChanged(value: unknown): Changed[] {
  if (!Array.isArray(value)) return []
  return value.flatMap((one): Changed[] => {
    const listed = personalSettings.find(
      ({ id, agent }) => agent && id === one?.id,
    )
    if (!listed) return []
    const was = readListed(listed, one.was)
    const now = readListed(listed, one.now)
    if ((was === null) !== (one.was === null)) return []
    if ((now === null) !== (one.now === null)) return []
    return [
      {
        id: listed.id,
        was,
        now,
        ...(typeof one.session_id === 'string' && {
          session_id: one.session_id,
        }),
      },
    ]
  })
}

let all: Changed[] = []
const listeners = new Set<() => void>()
function hold(next: Changed[]): void {
  all = next
  for (const listener of [...listeners]) listener()
}

/** What agents changed, for `EngineChoices`. */
export const changedByAgents: EngineChoice = {
  entry: BY_AGENT_ENTRY,
  receive: (value) => hold(readChanged(value)),
  storeWith: () => {},
}

const settingOf = (id: string) =>
  settingsInUse().find(({ entry }) => entry === id)

let last: readonly AgentChange[] = []
/** Those that still count: one the person has changed since is theirs. */
function standing(): readonly AgentChange[] {
  const next = all.flatMap(({ id, was, now, session_id }): AgentChange[] => {
    const listed = personalSettings.find((one) => one.id === id)
    const setting = settingOf(id)
    if (!listed || !setting || was === now || setting.chosen() !== now)
      return []
    return [
      {
        id,
        name: listed.name,
        now: inWords(listed, now),
        sessionId: session_id,
      },
    ]
  })
  if (JSON.stringify(next) !== JSON.stringify(last)) last = next
  return last
}
function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  const off = subscribeSettings(listener)
  return () => {
    listeners.delete(listener)
    off()
  }
}
export const useAgentsSettings = (): readonly AgentChange[] =>
  useSyncExternalStore(subscribe, standing, standing)

/** The person has answered to these. Read once more before it is written: an
 *  agent may have changed another one meanwhile. */
async function answered(done: readonly Changed[]): Promise<void> {
  const isOpen = (one: Changed) =>
    !done.some(({ id, now }) => id === one.id && now === one.now)
  hold(all.filter(isOpen))
  try {
    const stored = readChanged(await loadChoice(BY_AGENT_ENTRY))
    const open = stored.filter(isOpen) as Record<string, ChoiceValue | null>[]
    await storeChoice(BY_AGENT_ENTRY, open)
  } catch (error) {
    console.error('[console] the answer to an agent’s change was lost', error)
  }
}

/** Back to what the person had, in every browser. */
export function undoAgentsSetting(id: string): void {
  const one = all.find((change) => change.id === id)
  if (!one) return
  settingOf(id)?.write(one.was)
  void answered([one])
}

/** They stay, and the note goes. */
export function keepAgentsSettings(): void {
  void answered(all)
}
