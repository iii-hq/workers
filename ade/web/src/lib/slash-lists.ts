import { useCallback, useMemo, useSyncExternalStore } from 'react'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  COMPACT_COMMAND,
  fetchHarnessCommands,
  fetchSkillEntries,
  mergeSlashEntries,
  SKILL_PREFIX,
  SLASH_COMMANDS,
  type SlashCommand,
} from '@/lib/slash-commands'

/**
 * What the `/` menu lists: iii's own commands, those of the chat's harness and
 * the skills. The two that are fetched are kept for every composer of the
 * page, so a menu opens with what is known and a failed read costs nothing.
 */

/** A list this old is read again when a menu opens. */
const FRESH_MS = 30_000

interface SlashList {
  /** What the last read that worked brought. */
  entries: SlashCommand[] | null
  /** The last read failed; `entries` are from before it. */
  failed: boolean
  loading: boolean
  readAt: number
}

const NOTHING: SlashList = {
  entries: null,
  failed: false,
  loading: false,
  readAt: Number.NEGATIVE_INFINITY,
}
const SKILLS = 'skills'
const NO_COMMANDS: readonly SlashCommand[] = []
/** By source: `skills`, or a harness's id behind `harness:`. */
const lists = new Map<string, SlashList>()
const listeners = new Set<() => void>()

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function put(source: string, patch: Partial<SlashList>) {
  lists.set(source, { ...(lists.get(source) ?? NOTHING), ...patch })
  for (const listener of listeners) listener()
}

async function refresh(source: string, read: () => Promise<SlashCommand[]>) {
  const list = lists.get(source) ?? NOTHING
  if (list.loading || Date.now() - list.readAt < FRESH_MS) return
  put(source, { loading: true })
  try {
    const entries = await read()
    put(source, {
      entries,
      failed: false,
      loading: false,
      readAt: Date.now(),
    })
  } catch {
    put(source, { failed: true, loading: false })
  }
}

function useList(source: string): SlashList {
  return useSyncExternalStore(
    subscribe,
    () => lists.get(source) ?? NOTHING,
    () => NOTHING,
  )
}

export interface SlashEntries {
  entries: SlashCommand[]
  /** What the menu still has to say about its lists. */
  note: string | null
  /** A menu opened: reads what is missing or old. */
  refresh: () => void
}

/**
 * The menu's entries in a chat of `harness`. `compact`: iii's `/compact` works
 * there. `page`: the commands the page around the composer carries out.
 * `leads`: the `/` starts the message; behind other words only skills and what
 * says so (`anywhere`) do anything.
 */
export function useSlashEntries({
  harness,
  compact,
  page = NO_COMMANDS,
  leads,
}: {
  harness: string | undefined
  compact: boolean
  page?: readonly SlashCommand[]
  leads: boolean
}): SlashEntries {
  const other = harness && harness !== DEFAULT_HARNESS_ID ? harness : null
  const skills = useList(SKILLS)
  const own = useList(`harness:${other ?? ''}`)
  const entries = useMemo(() => {
    if (!leads) {
      return [
        ...page.filter((entry) => entry.anywhere),
        ...(skills.entries ?? []),
      ]
    }
    const commands = other ? (own.entries ?? []) : []
    // A skill the harness has itself comes as its own command.
    const known = new Set(commands.map((entry) => entry.command))
    const skillEntries = (skills.entries ?? []).filter(
      (entry) => !known.has(`/${entry.command.slice(SKILL_PREFIX.length)}`),
    )
    return mergeSlashEntries(
      [...commands, ...skillEntries],
      [
        ...page,
        ...SLASH_COMMANDS.filter(
          (entry) => compact || entry.command !== COMPACT_COMMAND,
        ),
      ],
    )
  }, [other, own.entries, skills.entries, compact, page, leads])
  const refreshAll = useCallback(() => {
    void refresh(SKILLS, fetchSkillEntries)
    if (other) {
      void refresh(`harness:${other}`, () => fetchHarnessCommands(other))
    }
  }, [other])
  const missing = [
    ...(skills.failed ? ['your skills'] : []),
    ...(other && own.failed && leads ? ["this agent's commands"] : []),
  ]
  const loading =
    (skills.loading && !skills.entries) ||
    (Boolean(other) && leads && own.loading && !own.entries)
  const note =
    missing.length > 0
      ? `Could not load ${missing.join(' and ')}. Open the menu again to retry.`
      : loading
        ? 'Loading more…'
        : null
  return { entries, note, refresh: refreshAll }
}
