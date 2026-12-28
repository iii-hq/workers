/**
 * The skills that are off in one chat (harness README, "Skills and MCP
 * servers, on or off"), as its message box needs them. One that is off is not
 * in the `/` menu, no phrase asks for it, and it goes along only when the
 * person picks it there by its full name, "for this message".
 */
import {
  type OffLevel,
  offLevel,
  type ToolSwitches,
  type ToolsPatch,
} from '@/lib/tool-switches'

export interface ChatSkills {
  /** Where the skill of this name is off for the chat; null: it's on. */
  off: (name: string) => OffLevel | null
  /** The chat belongs to a project, so "on" can mean only there. */
  inProject: boolean
  /** The chat's agent goes by the switches, so its own menu lacks them too. */
  agentObeys: boolean
  /** The person picked it although it is off. The switch stays, and the agent is
   *  told after each message that it is off again. */
  useOnce: (id: string) => void
  /** Whether they did, in this chat. */
  picked: (id: string) => boolean
  /** Switches it on, here, and it goes along with the draft already. */
  switchOn: (id: string, name: string) => void
}

/** By chat, for as long as the page lives: a message that comes back into the
 *  composer still has what was picked for it. So `/skill:` typed out again in
 *  that chat counts as picked too. */
const pickedIn = new Map<string, Set<string>>()

export function chatSkills({
  chatId,
  project,
  general,
  agentObeys = false,
  write,
}: {
  chatId: string
  /** The switches of the chat's project; null without one. */
  project: ToolSwitches | null
  general: ToolSwitches
  agentObeys?: boolean
  /** Saves `patch` in the chat's project, or in general without one. */
  write: (patch: ToolsPatch, name: string) => void
}): ChatSkills {
  const useOnce = (id: string) => {
    const picked = pickedIn.get(chatId) ?? new Set()
    pickedIn.set(chatId, picked.add(id))
  }
  return {
    off: (name) => offLevel(project, general, 'skills', name),
    inProject: project !== null,
    agentObeys,
    useOnce,
    picked: (id) => pickedIn.get(chatId)?.has(id) ?? false,
    switchOn: (id, name) => {
      useOnce(id)
      // A switch only where one is needed: on is what a name without one is.
      const needed = project && offLevel(null, general, 'skills', name)
      write({ skills: { [name]: needed ? true : null } }, name)
    },
  }
}

/** As a row and a line say it. */
export const OFF_WORDS: Record<OffLevel, string> = {
  project: 'off in this project',
  general: 'off in every project',
}
