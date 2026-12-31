import { useEffect, useMemo } from 'react'
import type { SavedSecret } from '@/lib/saved-secrets'
import {
  fuzzyFilterSlash,
  SKILL_PREFIX,
  type SlashCommand,
  slashCommandLabel,
} from '@/lib/slash-commands'
import { useSlashEntries } from '@/lib/slash-lists'
import { namesIt, searchSlash } from '@/lib/slash-search'
import type { MenuSection } from '../../lexical/FlipMenu'
import { SecretRow, SlashRow } from '../../lexical/MentionRow'
import type { MenuContent, MenuItem } from './menu-content'
import type { ComposerTrigger } from './trigger'
import { useSavedSecrets } from './use-saved-secrets'

/** Where an agent can ask for a secret. The menu gets names and nothing else. */
export interface SecretChoices {
  /** The secrets this chat keeps on this page. */
  names: readonly string[]
  /** Writes the reference to a kept or saved secret at the caret. */
  refer: (name: string) => void
  /** Opens "Add a secret". */
  add: () => void
}

const SKILLS: MenuSection = { key: 'skills', label: 'Skills' }
const SECRETS: MenuSection = { key: 'secrets', label: 'Secrets' }

const SIGNS = {
  skill: { sign: '$', title: 'Skills' },
  'skill-text': { sign: ':', title: "Insert a skill's text" },
}

/** `5 $`, `:D` and `:-p` are finished words, and Enter sends them. */
const TOO_SHORT = /^[_-]?.?$/u

/**
 * What `$` and `:` list: the skills, the best match first. `$` puts the
 * skill's name into the message, as `/skill:` does; `:` the text it has. Behind
 * `$` the secrets follow by name: those this chat keeps, then the saved ones.
 */
export function useSkillItems({
  trigger,
  insertText,
  secrets,
  run,
}: {
  trigger: ComposerTrigger | null
  /** Puts the text of the skill with this id where its name was typed. */
  insertText: (id: string) => void
  secrets?: SecretChoices
  /** Takes the typed letters out and then acts. */
  run: (act: () => void) => void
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
  const saved = useSavedSecrets(kind === 'skill' && secrets !== undefined)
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
  const named = (first: SlashCommand | undefined, typed: string) =>
    first !== undefined &&
    !TOO_SHORT.test(trigger.query) &&
    namesIt(typed, first)
  const skillFits = named(found[0], query)
  if (kind === 'skill' && secrets) {
    const known = new Map<string, SavedSecret | null>()
    for (const name of secrets.names) known.set(name, null)
    for (const secret of saved) {
      if (!known.has(secret.name)) known.set(secret.name, secret)
    }
    const matches = searchSlash(
      trigger.query,
      [...known.keys()].map((name) => ({
        command: `/${name}`,
        description: '',
      })),
    )
    const secretFits = named(matches[0], trigger.query)
    const fit = skillFits || secretFits ? 'name' : 'close'
    const skillRows = items.map((item) => ({ ...item, section: SKILLS }))
    const secretRows = matches.map(({ command }) => {
      const name = command.slice(1)
      return secretItem(name, known.get(name) ?? null, secrets, run)
    })
    // What was typed comes first: Enter takes the first row.
    const rows =
      secretFits && !skillFits
        ? [...secretRows, addSecretItem(secrets, run), ...skillRows]
        : [...skillRows, ...secretRows, addSecretItem(secrets, run)]
    return {
      items: rows,
      fit,
      note:
        note ??
        (fit === 'name'
          ? undefined
          : found.length + matches.length === 0
            ? 'No skill or secret of this name. It goes out as text.'
            : 'It goes out as text unless you pick one.'),
    }
  }
  const none = items.length === 0
  const fit = skillFits ? 'name' : 'close'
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

function secretItem(
  name: string,
  /** `null` for one this chat keeps. */
  saved: SavedSecret | null,
  secrets: SecretChoices,
  run: (act: () => void) => void,
): MenuItem {
  const text = {
    name,
    detail:
      saved === null
        ? 'Kept for this chat. The agent reads only this name.'
        : // First what to do: a phone has no room for more.
          `${saved.offered ? 'You approve it' : 'You type it in'} · ${saved.from}`,
  }
  return {
    key: `secret:${name}`,
    section: SECRETS,
    row: <SecretRow {...text} />,
    text,
    pick: () => run(() => secrets.refer(name)),
  }
}

function addSecretItem(
  secrets: SecretChoices,
  run: (act: () => void) => void,
): MenuItem {
  return {
    key: 'add-secret',
    section: SECRETS,
    row: <SecretRow name="Add a secret…" add />,
    pick: () => run(secrets.add),
  }
}
