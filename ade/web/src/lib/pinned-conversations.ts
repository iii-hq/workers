import { useMemo } from 'react'
import { sharedListState } from './shared-list-state'

/**
 * Pinned chats: the conversation ids the reader keeps at the top of the
 * list. Held by the engine, so a phone has the pins made at the desk, with a
 * copy in this browser (`sharedListState`).
 */
export const PINNED_CONVERSATIONS_KEY = 'iii-chat-pinned'

export function loadPinnedConversationIds(): string[] {
  if (typeof window === 'undefined') return []
  try {
    const raw = window.localStorage.getItem(PINNED_CONVERSATIONS_KEY)
    if (!raw) return []
    const parsed: unknown = JSON.parse(raw)
    return Array.isArray(parsed)
      ? parsed.filter((id): id is string => typeof id === 'string')
      : []
  } catch {
    return []
  }
}

export function savePinnedConversationIds(ids: readonly string[]): void {
  if (typeof window === 'undefined') return
  try {
    if (ids.length === 0)
      window.localStorage.removeItem(PINNED_CONVERSATIONS_KEY)
    else
      window.localStorage.setItem(
        PINNED_CONVERSATIONS_KEY,
        JSON.stringify([...new Set(ids)]),
      )
  } catch {
    /* Private mode or a full store: pins simply do not persist. */
  }
}

/** Toggle one id; newest pins go first so the Pinned section reads newest-first. */
export function togglePinnedId(ids: readonly string[], id: string): string[] {
  return ids.includes(id) ? ids.filter((x) => x !== id) : [id, ...ids]
}

/** Pin `id` at a place (an unpin taken back), or unpin it with `null`. */
export function setPinnedAt(
  ids: readonly string[],
  id: string,
  at: number | null,
): readonly string[] {
  if (at === null) return ids.includes(id) ? ids.filter((x) => x !== id) : ids
  if (ids.includes(id)) return ids
  return [...ids.slice(0, at), id, ...ids.slice(at)]
}

/**
 * Move `id` to land just before or after `targetId` (a drag dropped on a
 * row's upper or lower half). Unknown ids, or a drop on itself, change
 * nothing.
 */
export function movePinnedId(
  ids: readonly string[],
  id: string,
  targetId: string,
  place: 'before' | 'after',
): readonly string[] {
  if (id === targetId || !ids.includes(id) || !ids.includes(targetId))
    return ids
  const rest = ids.filter((x) => x !== id)
  const at = rest.indexOf(targetId) + (place === 'after' ? 1 : 0)
  const next = [...rest.slice(0, at), id, ...rest.slice(at)]
  return next.every((x, i) => x === ids[i]) ? ids : next
}

const strings = (value: unknown): string[] =>
  Array.isArray(value)
    ? value.filter((id): id is string => typeof id === 'string')
    : []

const pins = sharedListState<readonly string[]>({
  storageKey: PINNED_CONVERSATIONS_KEY,
  load: loadPinnedConversationIds,
  save: savePinnedConversationIds,
  stateKey: 'pins',
  parse: strings,
  adopt: (engine, browser) => [...new Set([...engine, ...browser])],
  isEmpty: (ids) => ids.length === 0,
})

/** Keep the pins in step with the engine's while a list shows them. */
export const connectPinnedConversations = pins.connect

const togglePin = (id: string) => {
  // Decided here: the change may be made again on another browser's pins.
  const pinned = !pins.read().includes(id)
  pins.update((current) =>
    current.includes(id) === pinned ? current : togglePinnedId(current, id),
  )
}
/** Put a pin back where it was, or take it off with `null`. */
const setPin = (id: string, at: number | null) =>
  pins.update((current) => setPinnedAt(current, id, at))
const movePin = (id: string, targetId: string, place: 'before' | 'after') =>
  pins.update((current) => movePinnedId(current, id, targetId, place))

export function usePinnedConversations() {
  const pinnedIds = pins.use()
  const pinned = useMemo(() => new Set(pinnedIds), [pinnedIds])
  return { pinnedIds, pinned, togglePin, setPin, movePin }
}
