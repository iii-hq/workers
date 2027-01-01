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
  /** The picks of an edit stay separate from the chat's unsent draft. */
  browse: (ids: readonly string[] | null) => void
  takePicks: () => ReadonlySet<string> | undefined
  picked: (id: string) => boolean
  /** Switches it on, here, and it goes along with the draft already. */
  switchOn: (id: string, name: string) => void
}

/** The unsent draft survives switching chats. On submit its picks move to
 *  the message, which can bring them back if it returns to the composer. */
const draftPicks = new Map<string, Set<string>>()

export function restoreSkillPicks(chatId: string, ids: readonly string[]) {
  if (ids.length === 0) return
  const picks = draftPicks.get(chatId) ?? new Set<string>()
  for (const id of ids) picks.add(id)
  draftPicks.set(chatId, picks)
}

export function chatSkills({
  chatId,
  edit = { current: null },
  project,
  general,
  agentObeys = false,
  write,
}: {
  chatId: string
  edit?: { current: Set<string> | null }
  /** The switches of the chat's project; null without one. */
  project: ToolSwitches | null
  general: ToolSwitches
  agentObeys?: boolean
  /** Saves `patch` in the chat's project, or in general without one. */
  write: (patch: ToolsPatch, name: string) => void
}): ChatSkills {
  const useOnce = (id: string) => {
    if (edit.current) edit.current.add(id)
    else restoreSkillPicks(chatId, [id])
  }
  return {
    off: (name) => offLevel(project, general, 'skills', name),
    inProject: project !== null,
    agentObeys,
    useOnce,
    picked: (id) => (edit.current ?? draftPicks.get(chatId))?.has(id) ?? false,
    browse: (ids) => {
      edit.current = ids === null ? null : new Set(ids)
    },
    takePicks: () => {
      const picks = edit.current ?? draftPicks.get(chatId)
      if (edit.current) edit.current = null
      else draftPicks.delete(chatId)
      return picks
    },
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
