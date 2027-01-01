import { createPrefStore } from '@iii-workers/editor-prefs'
import type { ItemAction } from '../types'
import type { Before } from './said-since'

/**
 * A write whose end isn't known: it is on its way, or no answer came. Kept
 * beside the drafts, so that a reload and another window know of it too, and
 * nobody sends the same words again without a warning.
 */
export interface OpenWrite {
  id: string
  /** When it was sent. */
  at: number
  action: ItemAction
  extra: Record<string, unknown>
  /** The entry of the conversation it was about. */
  about?: string
  before: Before
  /** What of it came from the drafts: what a dialog began with, and the
   * comments on lines. */
  from: From
  /** Only a reading after this one can show what became of it. */
  since: string
  /** Missing while it is on its way. */
  failure?: { code: string | null; message: string }
  /** What is said about it until then. */
  text?: string
  /** Its words are there, and gone from the drafts: only the action itself
   * isn't known. */
  posted?: boolean
}

export interface From {
  filled?: Record<string, unknown>
  comments?: string[]
}

/** After that nobody waits for it any more. */
const MAX_AGE_MS = 7 * 24 * 60 * 60_000

type Kept = Record<string, OpenWrite[]>

const isWrite = (value: unknown): value is OpenWrite => {
  const one = value as Partial<OpenWrite> | null
  return (
    typeof one?.id === 'string' &&
    typeof one.at === 'number' &&
    typeof one.action?.action === 'string' &&
    typeof one.extra === 'object' &&
    one.extra !== null &&
    Array.isArray(one.before?.said) &&
    Array.isArray(one.before.missing) &&
    typeof one.from === 'object' &&
    typeof one.since === 'string'
  )
}

const store = createPrefStore<Kept>({
  key: 'iii::items-open-writes',
  event: 'iii:items-open-writes',
  defaults: {},
  parse: (value) =>
    Object.fromEntries(
      Object.entries(value).flatMap(([key, writes]) => {
        const kept = (Array.isArray(writes) ? writes : [])
          .filter(isWrite)
          .filter(({ at }) => Date.now() - at < MAX_AGE_MS)
        return kept.length > 0 ? [[key, kept]] : []
      }),
    ),
})

// React Compiler knows a hook by its name; `store.use()` would stand still.
const useStored = store.use

const NONE: OpenWrite[] = []

/** `key` is `keyOf` the item. */
export const readOpen = (key: string) => store.read()[key] ?? NONE
export const useOpen = (key: string) => useStored()[0][key] ?? NONE

const changeOpen = (
  key: string,
  change: (writes: OpenWrite[]) => OpenWrite[],
) => store.write({ [key]: change(readOpen(key)) })

export const addOpen = (key: string, one: OpenWrite) =>
  changeOpen(key, (writes) => [...writes, one])

export const dropOpen = (key: string, id: string) =>
  changeOpen(key, (writes) => writes.filter((one) => one.id !== id))

export const changeOpenWrite = (
  key: string,
  id: string,
  what: Partial<Pick<OpenWrite, 'since' | 'failure' | 'text' | 'posted'>>,
) =>
  changeOpen(key, (writes) =>
    writes.map((one) => (one.id === id ? { ...one, ...what } : one)),
  )

const lockName = (key: string) => `iii::items ${key}`

/** Holds the item for one write; `null` when another window has it. */
export async function withLock<Result>(
  key: string,
  work: () => Promise<Result>,
): Promise<Result | null> {
  // Only there on https and localhost.
  if (!navigator.locks) return work()
  return navigator.locks.request(
    lockName(key),
    { ifAvailable: true },
    (lock) => (lock ? work() : null),
  )
}

/**
 * Finds writes that no window waits for any longer: the page was reloaded or
 * closed before the answer. Only looks at the lock, so it is in nobody's way.
 */
export async function findLeft(key: string): Promise<OpenWrite[]> {
  // First, so that none is meant that begins while the lock is looked up.
  const before = readOpen(key).filter(({ failure }) => !failure)
  if (before.length === 0) return []
  const locks = await navigator.locks?.query()
  if (locks?.held?.some(({ name }) => name === lockName(key))) return []
  // Another window may have found them meanwhile.
  return readOpen(key).filter(
    ({ id, failure }) => !failure && before.some((one) => one.id === id),
  )
}
