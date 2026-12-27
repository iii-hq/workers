import { useEffect, useMemo, useState } from 'react'
import { listSkills } from '@/lib/backend/directory-prompts'
import { getIiiClient } from '@/lib/iii-client'
import {
  COMPACT_COMMAND,
  fetchHarnessCommands,
  mergeSlashEntries,
  SLASH_COMMANDS,
  type SlashCommand,
  setDynamicSlashEntries,
} from '@/lib/slash-commands'

/**
 * What `/` offers: iii's skills, or another harness's own commands, after the
 * built-ins. Read again each time the menu opens, keeping the last list on
 * screen meanwhile. A send only expands skills this has offered
 * (`setDynamicSlashEntries`).
 */
export function useSlashCommands(
  open: boolean,
  harness: string | null,
  compact: boolean,
): SlashCommand[] {
  const [list, setList] = useState<{
    harness: string | null
    entries: SlashCommand[]
  } | null>(null)
  useEffect(() => {
    if (!open) return
    const read = async (): Promise<SlashCommand[]> => {
      if (harness) return fetchHarnessCommands(harness)
      const skills = await listSkills(await getIiiClient())
      return skills.map((skill) => ({
        command: `/skill:${skill.id}`,
        description: skill.description || skill.title,
      }))
    }
    read().then(
      (entries) => {
        // Also when the menu is closed by then: a skill typed out in full
        // still has to expand.
        setList({ harness, entries })
        if (!harness) setDynamicSlashEntries(entries)
      },
      // No answer: the built-ins, and whatever the last open brought.
      () => {},
    )
  }, [open, harness])
  // A list another harness left behind is not this one's.
  const entries = list?.harness === harness ? list.entries : null
  return useMemo(
    () =>
      mergeSlashEntries(
        entries ?? [],
        SLASH_COMMANDS.filter(
          (entry) => compact || entry.command !== COMPACT_COMMAND,
        ),
      ),
    [entries, compact],
  )
}
