/**
 * The person's favorite models.
 *
 * A favorite is a harness plus a model: the same model runs differently
 * through iii's own loop and through another agent, so starring it in one
 * says nothing about the other. This module is the list: what is stored, the
 * part of it one picker shows, the pure edits (star, unstar, move, effort),
 * and the hook that reads it. Nothing here touches the catalog itself.
 *
 * iii's first favorite is what a new chat starts on until the person has
 * started one, after which new chats follow their last chat's model (see
 * `loadLastModel` in `lib/storage`).
 */

import { useSyncExternalStore } from 'react'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import type { ModelId, ModelOption, ThinkingLevel } from '@/types/chat'

export interface PinnedModel {
  id: ModelId
  /** The effort the favorite applies when picked; `default` leaves the model's own. */
  effort: ThinkingLevel
  /**
   * The harness it was starred in. Absent on favorites kept from before they
   * had one: those belong to every harness that offers the model.
   */
  harness?: string
  /**
   * The harness its star was taken away in, in this tab. It keeps its place
   * and effort in memory, so a star that comes back there is the favorite it
   * was, but it is no favorite and is never stored. A change in another tab
   * forgets it: the list is then read anew.
   */
  off?: string
}

const STORAGE_KEY = 'iii-chat-favorite-models'
/**
 * Where the list was while it held five at most and no harness. It is read
 * until the first change and never written: a tab still open on that version
 * writes it back cut down to what it knows, which must not reach this list.
 */
const FORMER_KEY = 'iii-chat-pinned-models'
const CHANGE_EVENT = 'iii-pinned-models-change'

function isPinnedModel(value: unknown): value is PinnedModel {
  if (!value || typeof value !== 'object') return false
  const row = value as Record<string, unknown>
  return (
    typeof row.id === 'string' &&
    row.id.length > 0 &&
    typeof row.effort === 'string' &&
    row.effort.length > 0 &&
    (row.harness === undefined || typeof row.harness === 'string')
  )
}

/** The stored list; empty until the person stars a model. */
export function loadPinnedModels(): PinnedModel[] {
  try {
    const parsed: unknown = JSON.parse(
      localStorage.getItem(STORAGE_KEY) ??
        localStorage.getItem(FORMER_KEY) ??
        '[]',
    )
    return Array.isArray(parsed) ? dedupe(parsed.filter(isPinnedModel)) : []
  } catch {
    return []
  }
}

/** Store the list; every `usePinnedModels` gets it. */
export function savePinnedModels(list: readonly PinnedModel[]): void {
  snapshot = dedupe(list)
  try {
    localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify(snapshot.filter((entry) => !entry.off)),
    )
  } catch {
    /* best-effort */
  }
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new Event(CHANGE_EVENT))
  }
}

/**
 * iii's first favorite: what a new chat starts on before there was one. With
 * the models `offered` now, the first of those: a favorite whose provider is
 * away stays stored, and Manage models badges the next one.
 */
export function pinnedDefaultModel(
  offered: ReadonlySet<string> | null = null,
): PinnedModel | null {
  return (
    loadPinnedModels().find(
      (entry) =>
        inHarness(entry, DEFAULT_HARNESS_ID) &&
        (offered === null || offered.has(entry.id)),
    ) ?? null
  )
}

// `useSyncExternalStore` wants a stable snapshot between changes, so the
// parsed list is cached until a save (or another tab's storage event).
let snapshot: PinnedModel[] | undefined
const NONE: PinnedModel[] = []

function readSnapshot(): PinnedModel[] {
  if (snapshot === undefined) snapshot = loadPinnedModels()
  return snapshot
}

function subscribe(onChange: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (
      event.key === null ||
      event.key === STORAGE_KEY ||
      event.key === FORMER_KEY
    ) {
      snapshot = undefined
      onChange()
    }
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

/** The stored list, live, with those that lost their star in this tab (`off`). */
export function usePinnedModels(): PinnedModel[] {
  return useSyncExternalStore(subscribe, readSnapshot, () => NONE)
}

function inHarness(entry: PinnedModel, harness: string): boolean {
  return entry.harness === undefined || entry.harness === harness
}

function dedupe(list: readonly PinnedModel[]): PinnedModel[] {
  const seen = new Set<string>()
  return list.filter((entry) => {
    const key = JSON.stringify([entry.harness, entry.id])
    if (seen.has(key)) return false
    seen.add(key)
    return true
  })
}

/** The favorites a picker shows: this harness's, of the models it offers now. */
export function pinnedModelsFor(
  stored: readonly PinnedModel[],
  harness: string,
  options: readonly ModelOption[],
): PinnedModel[] {
  const offered = new Set(options.map((option) => option.id))
  const seen = new Set<ModelId>()
  return stored.filter((entry) => {
    if (entry.off || !inHarness(entry, harness) || !offered.has(entry.id))
      return false
    if (seen.has(entry.id)) return false
    seen.add(entry.id)
    return true
  })
}

/**
 * The stored list after the entries of `shown` took the order of `next`, which
 * holds the same models. All others (another harness's, a model whose provider
 * is away) keep their place.
 */
export function mergePinnedModels(
  stored: readonly PinnedModel[],
  shown: readonly PinnedModel[],
  next: readonly PinnedModel[],
): PinnedModel[] {
  const shownSet = new Set(shown)
  const queue = [...next]
  return stored.map((entry) =>
    shownSet.has(entry) ? (queue.shift() ?? entry) : entry,
  )
}

/**
 * Star a model, at `at` or at the end. An already starred one moves rather
 * than doubling, and takes the effort given.
 */
export function pinModel(
  list: readonly PinnedModel[],
  entry: PinnedModel,
  at?: number,
): PinnedModel[] {
  const existing = list.find((pinned) => pinned.id === entry.id)
  const without = list.filter((pinned) => pinned.id !== entry.id)
  const next = existing ? { ...existing, effort: entry.effort } : entry
  const index =
    at === undefined
      ? without.length
      : Math.max(0, Math.min(at, without.length))
  return [...without.slice(0, index), next, ...without.slice(index)]
}

/**
 * What `harness` can show of the list: its favorites, and those it unstarred.
 * A model is in it once (see `withStar`).
 */
export function listedIn(
  stored: readonly PinnedModel[],
  harness: string,
): PinnedModel[] {
  return stored.filter(
    (entry) =>
      inHarness(entry, harness) && (!entry.off || entry.off === harness),
  )
}

/**
 * The stored list with the model's star in this harness taken away, or given
 * back: at the place it had, else last.
 */
export function toggleStar(
  stored: readonly PinnedModel[],
  id: ModelId,
  harness: string,
  effort: ThinkingLevel,
): PinnedModel[] {
  const its = listedIn(stored, harness).find((entry) => entry.id === id)
  if (!its) return [...stored, { id, effort, harness }]
  const now = withStar(stored, its, its.off ? undefined : harness)
  return stored.map((entry) => (entry === its ? now : entry))
}

/**
 * The entry without its star in the harness `off`, or with it. A shared one
 * that another harness starred for itself meanwhile comes back as this
 * harness's own, or that harness would have the model twice.
 */
function withStar(
  stored: readonly PinnedModel[],
  { off: was, ...entry }: PinnedModel,
  off?: string,
): PinnedModel {
  if (off) return { ...entry, off }
  const elsewhere = stored.some(
    ({ id, harness }) => id === entry.id && harness !== undefined,
  )
  return was && entry.harness === undefined && elsewhere
    ? { ...entry, harness: was }
    : entry
}

/**
 * The stored list after `harness` put its models in the order of `next`. They
 * trade places among themselves; every other entry (another harness's, one
 * whose provider is away) stays where it is. A model that was not in the list
 * goes in right after the one before it, or before the next if it is first.
 */
export function arrangeModels(
  stored: readonly PinnedModel[],
  harness: string,
  next: readonly PinnedModel[],
): PinnedModel[] {
  const listed = new Map(
    listedIn(stored, harness).map((entry) => [entry.id, entry]),
  )
  const placed = new Map<ModelId, PinnedModel>()
  const slots: PinnedModel[] = []
  for (const { id, off } of next) {
    const entry = listed.get(id)
    if (!entry) continue
    slots.push(entry)
    placed.set(id, withStar(stored, entry, off))
  }
  const arranged = mergePinnedModels(stored, slots, [...placed.values()])
  for (const [index, { id, effort, off }] of next.entries()) {
    // One unstarred here and gone meanwhile, in another tab, has no place.
    if (placed.has(id) || off) continue
    const added = { id, effort, harness }
    const before = index > 0 && placed.get(next[index - 1].id)
    const after = next
      .slice(index + 1)
      .map((entry) => placed.get(entry.id))
      .find((entry) => entry !== undefined)
    const at = before
      ? arranged.indexOf(before) + 1
      : after
        ? arranged.indexOf(after)
        : arranged.length
    arranged.splice(at, 0, added)
    placed.set(id, added)
  }
  return arranged
}

/** The effort a favorite is used at, also of one whose star may come back. */
export function rememberEffort(
  stored: readonly PinnedModel[],
  id: ModelId,
  harness: string,
  effort: ThinkingLevel,
): PinnedModel[] {
  const its = listedIn(stored, harness).find((entry) => entry.id === id)
  return stored.map((entry) => (entry === its ? { ...entry, effort } : entry))
}

/** Move a favorite to `toIndex` (clamped); a model not starred is left alone. */
export function movePinnedModel(
  list: readonly PinnedModel[],
  id: ModelId,
  toIndex: number,
): PinnedModel[] {
  const entry = list.find((pinned) => pinned.id === id)
  return entry ? pinModel(list, entry, toIndex) : [...list]
}

export function isPinned(list: readonly PinnedModel[], id: ModelId): boolean {
  return list.some((pinned) => pinned.id === id)
}
