/**
 * The person's favorite models.
 *
 * A favorite is a harness plus a model: the same model runs differently
 * through iii's own loop and through another agent, so starring it in one
 * says nothing about the other. This module is the list: what is stored, the
 * part of it one harness has, the pure edits (star, unstar, effort),
 * and the hook that reads it. Nothing here touches the catalog itself.
 *
 * iii's first favorite is what a new chat starts on until the person has
 * started one, after which new chats follow their last chat's model (see
 * `loadLastModel` in `lib/storage`).
 */

import { useSyncExternalStore } from 'react'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  DEFAULT_THINKING_LEVEL,
  type ModelId,
  type ThinkingLevel,
} from '@/types/chat'
import { isTakenOver } from './level-notes'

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

/** A favorite starts chats, so not at a level only a person may switch on. */
const withStartingEffort = (entry: PinnedModel): PinnedModel =>
  isTakenOver(entry.effort)
    ? entry
    : { ...entry, effort: DEFAULT_THINKING_LEVEL }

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
    return Array.isArray(parsed)
      ? dedupe(parsed.filter(isPinnedModel).map(withStartingEffort))
      : []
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
 * away stays stored and is passed over.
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

/**
 * What `harness` can show of the list: its favorites, and those it unstarred.
 * A model is in it once, also when it is starred with and without a harness.
 */
export function listedIn(
  stored: readonly PinnedModel[],
  harness: string,
): PinnedModel[] {
  const seen = new Set<ModelId>()
  return stored.filter((entry) => {
    if (!inHarness(entry, harness) || (entry.off && entry.off !== harness))
      return false
    if (seen.has(entry.id)) return false
    seen.add(entry.id)
    return true
  })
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
  if (!its) return [...stored, withStartingEffort({ id, effort, harness })]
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

/** The model's star at place `to` among those of the harness; the others keep theirs. */
export function moveStar(
  stored: readonly PinnedModel[],
  id: ModelId,
  harness: string,
  to: number,
): PinnedModel[] {
  const its = listedIn(stored, harness).filter((entry) => !entry.off)
  const from = its.findIndex((entry) => entry.id === id)
  if (from < 0) return [...stored]
  const next = [...its]
  next.splice(to, 0, ...next.splice(from, 1))
  // They change places with each other only.
  return stored.map((entry) => {
    const at = its.indexOf(entry)
    return at < 0 ? entry : (next[at] ?? entry)
  })
}

/** The effort a favorite is used at, also of one whose star may come back. */
export function rememberEffort(
  stored: readonly PinnedModel[],
  id: ModelId,
  harness: string,
  effort: ThinkingLevel,
): PinnedModel[] {
  if (!isTakenOver(effort)) return [...stored]
  const its = listedIn(stored, harness).find((entry) => entry.id === id)
  return stored.map((entry) => (entry === its ? { ...entry, effort } : entry))
}
