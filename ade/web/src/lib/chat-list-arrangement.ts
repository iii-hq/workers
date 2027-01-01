import { useMemo } from 'react'
import { sharedListState } from './shared-list-state'

/**
 * How the reader arranged the chat list, beyond pins: what they archived and
 * the order they dragged projects and chats into. It is the reader's own
 * filing, not the sessions', so it is held beside the pins: by the engine,
 * with a copy in this browser (`sharedListState`).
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

function load(): ChatListArrangement {
  if (typeof window === 'undefined') return EMPTY_ARRANGEMENT
  try {
    const raw = window.localStorage.getItem(CHAT_LIST_ARRANGEMENT_KEY)
    return raw ? parseArrangement(JSON.parse(raw)) : EMPTY_ARRANGEMENT
  } catch {
    return EMPTY_ARRANGEMENT
  }
}

function save(arrangement: ChatListArrangement): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(
      CHAT_LIST_ARRANGEMENT_KEY,
      JSON.stringify(arrangement),
    )
  } catch {
    /* Private mode or a full store: the arrangement lasts this visit. */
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

const withOrWithout = (
  list: readonly string[],
  id: string,
  listed: boolean,
): readonly string[] => {
  if (list.includes(id) === listed) return list
  return listed ? [id, ...list] : list.filter((x) => x !== id)
}

const union = (a: readonly string[], b: readonly string[]) => [
  ...new Set([...a, ...b]),
]

/** The engine's filing with this browser's added: what either archived is
 *  archived, and an order the engine has wins over the browser's. */
export function adoptArrangement(
  engine: ChatListArrangement,
  browser: ChatListArrangement,
): ChatListArrangement {
  return {
    archivedChats: union(engine.archivedChats, browser.archivedChats),
    archivedGroups: union(engine.archivedGroups, browser.archivedGroups),
    groupOrder: union(engine.groupOrder, browser.groupOrder),
    rowOrder: { ...browser.rowOrder, ...engine.rowOrder },
  }
}

const state = sharedListState<ChatListArrangement>({
  storageKey: CHAT_LIST_ARRANGEMENT_KEY,
  load,
  save,
  stateKey: 'arrangement',
  parse: parseArrangement,
  adopt: adoptArrangement,
  isEmpty: (a) =>
    a.archivedChats.length === 0 &&
    a.archivedGroups.length === 0 &&
    a.groupOrder.length === 0 &&
    Object.keys(a.rowOrder).length === 0,
})

/** Keep the arrangement in step with the engine's while a list shows it. */
export const connectChatListArrangement = state.connect

const archiveChat = (id: string, archived: boolean) =>
  state.update((a) => {
    const archivedChats = withOrWithout(a.archivedChats, id, archived)
    return archivedChats === a.archivedChats ? a : { ...a, archivedChats }
  })

const archiveGroup = (key: string, archived: boolean) =>
  state.update((a) => {
    const archivedGroups = withOrWithout(a.archivedGroups, key, archived)
    return archivedGroups === a.archivedGroups ? a : { ...a, archivedGroups }
  })

/** Move a root chat within its group; `onScreen` is the group's order now. */
const moveRow = (
  groupKey: string,
  onScreen: readonly string[],
  id: string,
  targetId: string,
  place: 'before' | 'after',
) =>
  state.update((a) => {
    const next = moveBeside(onScreen, id, targetId, place)
    return next === onScreen
      ? a
      : { ...a, rowOrder: { ...a.rowOrder, [groupKey]: next } }
  })

/** Move a project group; `onScreen` is the projects' order now. */
const moveGroup = (
  onScreen: readonly string[],
  key: string,
  targetKey: string,
  place: 'before' | 'after',
) =>
  state.update((a) => {
    const next = moveBeside(onScreen, key, targetKey, place)
    return next === onScreen ? a : { ...a, groupOrder: next }
  })

export function useChatListArrangement() {
  const arrangement = state.use()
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
    archiveChat,
    archiveGroup,
    moveRow,
    moveGroup,
  }
}
