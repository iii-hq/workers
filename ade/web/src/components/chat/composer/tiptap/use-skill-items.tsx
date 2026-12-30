import { useEffect, useMemo } from 'react'
import {
  fuzzyFilterSlash,
  SKILL_PREFIX,
  slashCommandLabel,
} from '@/lib/slash-commands'
import { useSlashEntries } from '@/lib/slash-lists'
import { namesIt } from '@/lib/slash-search'
import { SlashRow } from '../../lexical/MentionRow'
import type { MenuContent, MenuItem } from './menu-content'
import type { ComposerTrigger } from './trigger'

const SIGNS = {
  skill: { sign: '$', title: 'Skills' },
  'skill-text': { sign: ':', title: "Insert a skill's text" },
}

/** `5 $`, `:D` and `:-p` are finished words, and Enter sends them. */
const TOO_SHORT = /^[_-]?.?$/u

/**
 * What `$` and `:` list: the skills, the best match first. `$` puts the
 * skill's name into the message, as `/skill:` does; `:` the text it has.
 */
export function useSkillItems({
  trigger,
  insertText,
}: {
  trigger: ComposerTrigger | null
  /** Puts the text of the skill with this id where its name was typed. */
  insertText: (id: string) => void
}): MenuContent {
  const kind =
    trigger?.kind === 'skill' || trigger?.kind === 'skill-text'
      ? trigger.kind
      : null
  // Among skills alone, so `$sk` is a skill's name and not `/skill:` begun.
  const query = kind && trigger ? `skill:${trigger.query}` : null
  const { entries, note, refresh } = useSlashEntries({
    harness: undefined,
    compact: false,
    leads: false,
  })
  const open = query !== null
  useEffect(() => {
    if (open) refresh()
  }, [open, refresh])
  const found = useMemo(
    () => (query === null ? [] : fuzzyFilterSlash(query, entries)),
    [query, entries],
  )
  if (!trigger || query === null || kind === null) return { items: [] }

  const { sign, title } = SIGNS[kind]
  const items = found.map((entry): MenuItem => {
    const id = entry.command.slice(SKILL_PREFIX.length)
    const text = {
      name: slashCommandLabel(entry.command),
      detail: entry.description,
    }
    return {
      key: entry.command,
      row: (
        <SlashRow sign={sign} {...text} origin={entry.origin} hint={false} />
      ),
      text: { ...text, origin: entry.origin?.label },
      pick: kind === 'skill' ? `${entry.command} ` : () => insertText(id),
    }
  })
  const none = items.length === 0
  const fit =
    !none && !TOO_SHORT.test(trigger.query) && namesIt(query, found[0])
      ? 'name'
      : 'close'
  return {
    title: none ? undefined : title,
    items,
    count: items.length,
    fit,
    note:
      note ??
      (none
        ? 'No skill of this name. It goes out as text.'
        : fit === 'name'
          ? undefined
          : 'It goes out as text unless you pick one.'),
  }
}
