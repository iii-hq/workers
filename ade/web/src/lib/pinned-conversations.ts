import { useCallback, useMemo } from 'react'
import { savedState, useSavedState } from '@/hooks/use-saved-state'

/**
 * Pinned chats: a per-browser list of conversation ids the reader keeps at
 * the top of the sidebar. A UI affordance like the list view, so it lives
 * in localStorage beside it rather than in session metadata.
 */
export const PINNED_CONVERSATIONS_KEY = 'iii-chat-pinned'

const SAVED_PINS = savedState<readonly string[]>({
  key: PINNED_CONVERSATIONS_KEY,
  parse(raw) {
    try {
      const parsed: unknown = JSON.parse(raw ?? '[]')
      return Array.isArray(parsed)
        ? parsed.filter((id): id is string => typeof id === 'string')
        : []
    } catch {
      return []
    }
  },
  format: (ids) =>
    ids.length === 0 ? null : JSON.stringify([...new Set(ids)]),
})

/** Toggle one id; newest pins go first so the Pinned section reads newest-first. */
export function togglePinnedId(ids: readonly string[], id: string): string[] {
  return ids.includes(id) ? ids.filter((x) => x !== id) : [id, ...ids]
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

export function usePinnedConversations(): {
  pinnedIds: readonly string[]
  pinned: ReadonlySet<string>
  togglePin: (id: string) => void
  movePin: (id: string, targetId: string, place: 'before' | 'after') => void
} {
  const [pinnedIds, setPinnedIds] = useSavedState(SAVED_PINS)
  const togglePin = useCallback(
    (id: string) => setPinnedIds((current) => togglePinnedId(current, id)),
    [setPinnedIds],
  )
  const movePin = useCallback(
    (id: string, targetId: string, place: 'before' | 'after') => {
      setPinnedIds((current) => movePinnedId(current, id, targetId, place))
    },
    [setPinnedIds],
  )
  const pinned = useMemo(() => new Set(pinnedIds), [pinnedIds])
  return { pinnedIds, pinned, togglePin, movePin }
}
