import { useEffect, useMemo } from 'react'
import { fuzzyFilterSlash, slashCommandLabel } from '@/lib/slash-commands'
import { useSlashEntries } from '@/lib/slash-lists'
import { namesIt } from '@/lib/slash-search'
import { SlashRow } from '../../lexical/MentionRow'
import type { ComposerCommandsHost } from '../host'
import type { MenuContent, MenuItem } from './menu-content'
import type { ComposerTrigger } from './trigger'

/**
 * What `/` lists: iii's commands, those of the chat's agent and of the
 * workers, and the skills, the best match first.
 */
export function useSlashItems({
  trigger,
  harness,
  compact,
  page,
  run,
}: {
  trigger: ComposerTrigger | null
  harness: string | undefined
  compact: boolean
  page: ComposerCommandsHost['slash']
  /** Takes the typed letters out and then acts. */
  run: (act: () => void) => void
}): MenuContent {
  const query = trigger?.kind === 'slash' ? trigger.query : null
  const { entries, note, refresh } = useSlashEntries({
    harness,
    compact,
    page,
    leads: trigger?.leads ?? true,
  })
  const open = query !== null
  // Also when the chat moves to another harness under the open menu.
  useEffect(() => {
    if (open) refresh()
  }, [open, refresh])
  const found = useMemo(
    () => (query === null ? [] : fuzzyFilterSlash(query, entries)),
    [query, entries],
  )
  if (query === null) return { items: [] }

  const items = found.map((entry): MenuItem => {
    const act = entry.run
    const text = {
      name: slashCommandLabel(entry.command),
      detail: entry.disabled ?? entry.description,
    }
    return {
      key: entry.command,
      id: entry.id,
      row: <SlashRow {...text} origin={entry.origin} hint={false} />,
      text: { ...text, origin: entry.origin?.label },
      disabled: Boolean(entry.disabled),
      pick: act ? () => run(act) : `${entry.command} `,
    }
  })
  const none = items.length === 0
  const fit = !none && namesIt(query, found[0]) ? 'name' : 'close'
  return {
    title: none ? undefined : 'Commands and skills',
    items,
    count: items.length,
    fit,
    note:
      note ??
      (none
        ? 'No matching command. It goes out as text.'
        : fit === 'name'
          ? undefined
          : 'No command of this name. It goes out as text unless you pick one.'),
  }
}
