/**
 * Resolved mentions, shared by every pill and preview in the tab: one get
 * call per item per minute however many places show it, stale views kept
 * on screen while they refresh.
 */

import { useEffect, useMemo, useSyncExternalStore } from 'react'
import { getLiveMentionView, subscribeLiveMentionViews } from './live-views'
import {
  findMentionProvider,
  getMentionProvidersSnapshot,
  loadMentionProviders,
} from './providers'
import {
  getMentionRuntime,
  mentionRuntimeGeneration,
  onMentionRuntimeReset,
} from './runtime'
import { mentionKey } from './token'
import type { MentionItem, MentionView } from './types'

export type MentionViewState =
  | { status: 'loading' }
  | { status: 'ready'; view: MentionView }
  /** `label`: what it was last called here, when that is known. */
  | { status: 'missing'; label?: string }
  | { status: 'error'; message: string }
  | { status: 'unknown-provider' }

export const VIEW_TTL_MS = 60_000
const VIEW_CACHE_MAX = 500

interface Entry {
  state: MentionViewState
  /** When `state` was fetched; 0 = provisional (refresh on first read). */
  at: number
  inflight: boolean
  /** The read this entry waits for: the answer of an earlier one is dropped. */
  read?: number
  /** Renamed to this while a read was on its way, which may not know it yet. */
  expect?: string
  /** The newest change its name is known to hold: an older rename is no news. */
  renamedAt?: number
}

let lastRead = 0
/** Reads on their way whose item was deleted since: their answer is older. */
const outdated = new Set<number>()

/** Counts `refreshMentionViews`, so that whatever shows an item reads again. */
let round = 0

const LOADING: MentionViewState = { status: 'loading' }
const entries = new Map<string, Entry>()
const listeners = new Set<() => void>()

function emit(): void {
  for (const listener of [...listeners]) listener()
}

onMentionRuntimeReset(() => {
  entries.clear()
  emit()
})

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

function setEntry(key: string, entry: Entry): void {
  entries.delete(key)
  entries.set(key, entry)
  if (entries.size > VIEW_CACHE_MAX) {
    // One that waits for its read stays: it knows what the answer may miss.
    for (const [oldest, { inflight }] of entries) {
      if (inflight || oldest === key) continue
      entries.delete(oldest)
      break
    }
  }
  emit()
}

export function getMentionViewState(
  name: string,
  id: string,
): MentionViewState {
  return entries.get(mentionKey(name, id))?.state ?? LOADING
}

function isStale(entry: Entry | undefined): boolean {
  if (!entry) return true
  if (entry.inflight) return false
  return Date.now() - entry.at >= VIEW_TTL_MS
}

/** Fetch one item's view unless a fresh one (or a fetch) is already there. */
export async function requestMentionView(
  name: string,
  id: string,
  { force = false }: { force?: boolean } = {},
): Promise<void> {
  const key = mentionKey(name, id)
  const existing = entries.get(key)
  if (!force && !isStale(existing)) return
  if (existing?.inflight) return
  const generation = mentionRuntimeGeneration()
  lastRead += 1
  const read = lastRead
  // A stale view stays on screen while it refreshes, a deleted item's too.
  const shown =
    existing?.state.status === 'ready' || existing?.state.status === 'missing'
      ? existing.state
      : LOADING
  setEntry(key, {
    state: shown,
    at: existing?.at ?? 0,
    inflight: true,
    read,
    renamedAt: existing?.renamedAt,
  })

  const settle = (state: MentionViewState) => {
    if (outdated.delete(read)) return
    if (generation !== mentionRuntimeGeneration()) return
    const now = entries.get(key)
    if (now && now.read !== read) return
    // The answer can be newer than the rename that came while it was read.
    const expect =
      changedAt(state) > (now?.renamedAt ?? 0) ? undefined : now?.expect
    // A refresh that fails keeps the view it had. Either way it goes by the
    // newest name, also when the read below for the rest fails.
    const keep =
      state.status === 'error' && shown.status !== 'loading'
        ? withLabel(id, shown, expect)
        : withLabel(id, state, expect)
    setEntry(key, {
      state: keep,
      at: Date.now(),
      inflight: false,
      renamedAt: Math.max(now?.renamedAt ?? 0, changedAt(state)),
    })
    if (
      expect !== undefined &&
      state.status === 'ready' &&
      state.view.label !== expect
    ) {
      void requestMentionView(name, id, { force: true })
    }
  }

  if (getMentionProvidersSnapshot().status !== 'ready') {
    await loadMentionProviders()
  }
  const provider = findMentionProvider(name)
  if (!provider) {
    settle(
      getMentionProvidersSnapshot().status === 'ready'
        ? { status: 'unknown-provider' }
        : { status: 'error', message: 'mention providers unavailable' },
    )
    return
  }
  try {
    const view = await getMentionRuntime().get(provider, id)
    settle(
      view
        ? { status: 'ready', view }
        : { status: 'missing', label: labelOf(shown) },
    )
  } catch (error) {
    settle({
      status: 'error',
      message: error instanceof Error ? error.message : String(error),
    })
  }
}

/**
 * Show something right away for an item just picked from a menu: its
 * search row stands in as the view until the real one lands.
 */
export function primeMentionView(name: string, item: MentionItem): void {
  const key = mentionKey(name, item.id)
  if (entries.get(key)?.state.status === 'ready') return
  setEntry(key, {
    state: {
      status: 'ready',
      view: {
        id: item.id,
        label: item.label,
        hint: item.hint,
        description: item.description,
        icon: item.icon,
        color: item.color,
      },
    },
    at: 0,
    inflight: false,
  })
}

/** When the item last changed, as its view says; 0 when it doesn't. */
function changedAt(state: MentionViewState): number {
  const at = state.status === 'ready' ? state.view.updated_at : undefined
  return (at && Date.parse(at)) || 0
}

/** `state` under its new name, which is enough to show an item not read yet. */
function withLabel(
  id: string,
  state: MentionViewState,
  label?: string,
): MentionViewState {
  if (label === undefined) return state
  if (state.status === 'ready')
    return { ...state, view: { ...state.view, label } }
  return state.status === 'loading' || state.status === 'error'
    ? { status: 'ready', view: { id, label } }
    : state
}

function labelOf(state: MentionViewState): string | undefined {
  if (state.status === 'ready') return state.view.label
  return state.status === 'missing' ? state.label : undefined
}

/**
 * An item is called `label` since `at`: read it again if something shows it
 * under another name. A read already on its way may have missed the change, so
 * its answer is checked against the name.
 */
export function mentionRenamed(
  name: string,
  id: string,
  label: string,
  at: number,
): void {
  const entry = entries.get(mentionKey(name, id))
  if (!entry || at < (entry.renamedAt ?? 0)) return
  entry.renamedAt = at
  const same =
    entry.state.status === 'ready' && entry.state.view.label === label
  if (same && !entry.inflight) return
  // The new name is known: the read is for the rest, and may fail.
  setEntry(mentionKey(name, id), {
    ...entry,
    state: withLabel(id, entry.state, label),
    expect: entry.inflight ? label : undefined,
  })
  if (!entry.inflight) void requestMentionView(name, id, { force: true })
}

/**
 * An item was deleted: whatever shows it says so at once. No read, which could
 * fail, and the answer of one already on its way no longer counts. `lastLabel`:
 * what the caller knows it was called last.
 */
export function mentionDeleted(
  name: string,
  id: string,
  lastLabel?: string,
): void {
  const key = mentionKey(name, id)
  const entry = entries.get(key)
  const live = getLiveMentionView(name, id)
  if (!entry && !live) return
  if (entry?.inflight && entry.read !== undefined) outdated.add(entry.read)
  const label = lastLabel ?? live?.label ?? (entry && labelOf(entry.state))
  setEntry(key, {
    state: { status: 'missing', label },
    at: Date.now(),
    inflight: false,
  })
}

/**
 * Changes may have been missed, as in a break of the connection: every view is
 * old, and what is on screen reads its own again. It stays on screen meanwhile.
 * A read on its way is given up, as its answer may never come.
 */
export function refreshMentionViews(): void {
  for (const [key, entry] of entries) {
    if (entry.inflight && entry.read !== undefined) outdated.add(entry.read)
    entries.set(key, { ...entry, at: 0, inflight: false, read: undefined })
  }
  round += 1
  emit()
}

/** Drop cached views (all of a provider's, or one item's). */
export function invalidateMentionViews(name?: string, id?: string): void {
  if (name !== undefined && id !== undefined) {
    entries.delete(mentionKey(name, id))
  } else if (name !== undefined) {
    for (const key of [...entries.keys()]) {
      if (key.startsWith(`${name}\u0000`)) entries.delete(key)
    }
  } else {
    entries.clear()
  }
  emit()
}

/**
 * One mention's view, fetched on first use and refreshed when stale. What the
 * tab holds live (`live-views`) shows at once and wins over the cached answer.
 * `readLive: false` leaves an item the tab holds unread, for a reader that
 * needs no more than its name.
 */
export function useMentionView(
  name: string,
  id: string,
  { readLive = true }: { readLive?: boolean } = {},
): MentionViewState {
  const cached = useSyncExternalStore(
    subscribe,
    () => getMentionViewState(name, id),
    () => getMentionViewState(name, id),
  )
  const live = useSyncExternalStore(
    subscribeLiveMentionViews,
    () => getLiveMentionView(name, id),
    () => getLiveMentionView(name, id),
  )
  const isLive = live !== undefined
  const refreshes = useSyncExternalStore(
    subscribe,
    () => round,
    () => round,
  )
  useEffect(() => {
    void refreshes
    if (isLive && !readLive) return
    void requestMentionView(name, id)
  }, [name, id, isLive, readLive, refreshes])
  return useMemo(() => {
    if (!live) return cached
    const view = cached.status === 'ready' ? cached.view : { id }
    return { status: 'ready', view: { ...view, ...live } }
  }, [cached, live, id])
}
