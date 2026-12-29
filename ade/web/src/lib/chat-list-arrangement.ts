import { useCallback, useEffect, useMemo, useState } from 'react'

/**
 * How the reader arranged the chat list, beyond pins: what they archived and
 * the order they dragged projects and chats into. Per browser, like pins and
 * the list view: it is the reader's own filing, not the sessions'.
 *
 * Everything is keyed by the sidebar's group keys (`chat-project:<id>`,
 * `project:<path>`), so one record serves chat projects and folder groups.
 */
export interface ChatListArrangement {
  /** Root chats moved out of the way, newest archive first. */
  archivedChats: readonly string[]
  /** Project group keys archived: the project and all its chats. */
  archivedGroups: readonly string[]
  /** Project group keys in the order the reader put them. */
  groupOrder: readonly string[]
  /** Per group key, its root chats in the order the reader put them. */
  rowOrder: Readonly<Record<string, readonly string[]>>
}

export const EMPTY_ARRANGEMENT: ChatListArrangement = {
  archivedChats: [],
  archivedGroups: [],
  groupOrder: [],
  rowOrder: {},
}

export const CHAT_LIST_ARRANGEMENT_KEY = 'iii-chat-arrangement'

const strings = (value: unknown): string[] =>
  Array.isArray(value)
    ? value.filter((v): v is string => typeof v === 'string')
    : []

export function parseArrangement(value: unknown): ChatListArrangement {
  if (!value || typeof value !== 'object') return EMPTY_ARRANGEMENT
  const raw = value as Record<string, unknown>
  const rowOrder: Record<string, string[]> = {}
  if (raw.rowOrder && typeof raw.rowOrder === 'object') {
    for (const [key, ids] of Object.entries(raw.rowOrder)) {
      const list = strings(ids)
      if (list.length > 0) rowOrder[key] = list
    }
  }
  return {
    archivedChats: strings(raw.archivedChats),
    archivedGroups: strings(raw.archivedGroups),
    groupOrder: strings(raw.groupOrder),
    rowOrder,
  }
}

/** The arrangement the browser would not store: it lasts this visit. */
let unsaved: ChatListArrangement | null = null

// Another window's is newer, also while no list is on screen here.
if (typeof window !== 'undefined') {
  window.addEventListener('storage', (event) => {
    if (event.key === CHAT_LIST_ARRANGEMENT_KEY) unsaved = null
  })
}

function load(): ChatListArrangement {
  if (typeof window === 'undefined') return EMPTY_ARRANGEMENT
  if (unsaved) return unsaved
  try {
    const raw = window.localStorage.getItem(CHAT_LIST_ARRANGEMENT_KEY)
    return raw ? parseArrangement(JSON.parse(raw)) : EMPTY_ARRANGEMENT
  } catch {
    return EMPTY_ARRANGEMENT
  }
}

/** The archived projects' group keys, for a reader outside the list. */
export function loadArchivedGroups(): ReadonlySet<string> {
  return new Set(load().archivedGroups)
}

function save(arrangement: ChatListArrangement): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(
      CHAT_LIST_ARRANGEMENT_KEY,
      JSON.stringify(arrangement),
    )
    unsaved = null
  } catch {
    /* Private mode or a full store. */
    unsaved = arrangement
  }
}

/**
 * `items` in the saved order: anything the saved list does not name yet (a
 * new chat, a new project) leads in its own order, so what is new is seen
 * first; the rest follow as the reader arranged them.
 */
export function applySavedOrder<T>(
  items: readonly T[],
  keyOf: (item: T) => string,
  saved: readonly string[] | undefined,
): T[] {
  if (!saved || saved.length === 0) return [...items]
  const rank = new Map(saved.map((key, index) => [key, index]))
  const fresh = items.filter((item) => !rank.has(keyOf(item)))
  const known = items
    .filter((item) => rank.has(keyOf(item)))
    .sort((a, b) => (rank.get(keyOf(a)) ?? 0) - (rank.get(keyOf(b)) ?? 0))
  return [...fresh, ...known]
}

/**
 * Move `id` to land just before or after `targetId` within `current` (the
 * order on screen). Returns `current` itself when nothing moves.
 */
export function moveBeside(
  current: readonly string[],
  id: string,
  targetId: string,
  place: 'before' | 'after',
): readonly string[] {
  if (id === targetId || !current.includes(id) || !current.includes(targetId))
    return current
  const rest = current.filter((x) => x !== id)
  const at = rest.indexOf(targetId) + (place === 'after' ? 1 : 0)
  const next = [...rest.slice(0, at), id, ...rest.slice(at)]
  return next.every((x, i) => x === current[i]) ? current : next
}

const toggled = (list: readonly string[], id: string): string[] =>
  list.includes(id) ? list.filter((x) => x !== id) : [id, ...list]

/** Heard by the lists of this page: `storage` tells only the other windows. */
const CHANGED = 'iii-chat-arrangement-changed'

export function isChatArchived(id: string): boolean {
  return load().archivedChats.includes(id)
}

/** Archive a root chat, whether or not a list is on screen. Never takes one
    back that is archived already. */
export function archiveChat(id: string): void {
  const now = load()
  if (now.archivedChats.includes(id)) return
  save({ ...now, archivedChats: [id, ...now.archivedChats] })
  window.dispatchEvent(new Event(CHANGED))
}

export function useChatListArrangement(): {
  arrangement: ChatListArrangement
  archivedChats: ReadonlySet<string>
  archivedGroups: ReadonlySet<string>
  toggleArchiveChat: (id: string) => void
  toggleArchiveGroup: (key: string) => void
  /** Move a root chat within its group; `onScreen` is the group's order now. */
  moveRow: (
    groupKey: string,
    onScreen: readonly string[],
    id: string,
    targetId: string,
    place: 'before' | 'after',
  ) => void
  /** Move a project group; `onScreen` is the projects' order now. */
  moveGroup: (
    onScreen: readonly string[],
    key: string,
    targetKey: string,
    place: 'before' | 'after',
  ) => void
} {
  const [arrangement, setArrangement] = useState(load)
  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (event.key !== CHAT_LIST_ARRANGEMENT_KEY) return
      setArrangement(load())
    }
    const onChanged = () => setArrangement(load())
    window.addEventListener('storage', onStorage)
    window.addEventListener(CHANGED, onChanged)
    return () => {
      window.removeEventListener('storage', onStorage)
      window.removeEventListener(CHANGED, onChanged)
    }
  }, [])
  const update = useCallback(
    (change: (current: ChatListArrangement) => ChatListArrangement) => {
      setArrangement((current) => {
        const next = change(current)
        if (next !== current) save(next)
        return next
      })
    },
    [],
  )
  const toggleArchiveChat = useCallback(
    (id: string) =>
      update((a) => ({ ...a, archivedChats: toggled(a.archivedChats, id) })),
    [update],
  )
  const toggleArchiveGroup = useCallback(
    (key: string) =>
      update((a) => ({ ...a, archivedGroups: toggled(a.archivedGroups, key) })),
    [update],
  )
  const moveRow = useCallback(
    (
      groupKey: string,
      onScreen: readonly string[],
      id: string,
      targetId: string,
      place: 'before' | 'after',
    ) =>
      update((a) => {
        const next = moveBeside(onScreen, id, targetId, place)
        return next === onScreen
          ? a
          : { ...a, rowOrder: { ...a.rowOrder, [groupKey]: next } }
      }),
    [update],
  )
  const moveGroup = useCallback(
    (
      onScreen: readonly string[],
      key: string,
      targetKey: string,
      place: 'before' | 'after',
    ) =>
      update((a) => {
        const next = moveBeside(onScreen, key, targetKey, place)
        return next === onScreen ? a : { ...a, groupOrder: next }
      }),
    [update],
  )
  const archivedChats = useMemo(
    () => new Set(arrangement.archivedChats),
    [arrangement.archivedChats],
  )
  const archivedGroups = useMemo(
    () => new Set(arrangement.archivedGroups),
    [arrangement.archivedGroups],
  )
  return {
    arrangement,
    archivedChats,
    archivedGroups,
    toggleArchiveChat,
    toggleArchiveGroup,
    moveRow,
    moveGroup,
  }
}
