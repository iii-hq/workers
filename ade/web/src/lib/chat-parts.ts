import { useEffect, useSyncExternalStore } from 'react'
import { matchesKeybinding } from '@/lib/keybindings/registry'
import { registerPageCommands } from '@/lib/page-commands'
import type { ChatListRegistration, PageCommand } from '@/types/injectable-ui'

/**
 * Which part draws the chat list: the ADE's own, or one a worker offers
 * (`host.chat.registerList`). A worker only offers; the person chooses, per
 * browser. An offered part costs nothing until it is chosen: its code loads
 * then, not at startup.
 */

/** The ADE's own list. */
export const BUILT_IN_PART = 'built-in'

const LIST_KEY = 'iii-chat-list-part'
const STARTING_KEY = 'iii-chat-list-part-starting'
/** A first draw that has not ended after this long hung its tab. */
const HUNG_AFTER_MS = 3_000

const TITLE_CHARS = 60
const DESCRIPTION_CHARS = 120

/** A worker's words for Settings: one line, short, and nothing in it hidden. */
export function plainWords(text: string, most: number): string {
  const line = text.replace(/\s+/gu, ' ').trim()
  const shown = line.replace(
    /[\p{C}\p{Default_Ignorable_Code_Point}]/gu,
    (char) =>
      `U+${(char.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, '0')}`,
  )
  const chars = [...shown]
  return chars.length > most ? `${chars.slice(0, most - 1).join('')}…` : shown
}

export interface RegisteredChatList extends ChatListRegistration {
  /** The first part of the script's path, and the id. */
  key: string
  scope: string
  path: string
  /** Names its code: the hashes of the script and of the scope's modules. */
  revision: string
  readRevision: () => string
}

/** Every registration, the newest last: it wins for its name, and the one
 *  before it is back when a reload that brought it fails. */
let registrations: readonly RegisteredChatList[] = []
let offered: readonly RegisteredChatList[] = []
function setRegistrations(next: readonly RegisteredChatList[]): void {
  registrations = next
  offered = [...new Map(next.map((list) => [list.key, list])).values()]
  emit()
}
const listeners = new Set<() => void>()
const emit = () => {
  for (const listener of [...listeners]) listener()
}
function subscribe(listener: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key !== LIST_KEY && event.key !== null) return
    // Another tab could write: what it chose counts.
    unsaved = null
    listener()
  }
  listeners.add(listener)
  window.addEventListener('storage', onStorage)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
  }
}

/** What a worker offers, checked: throws at the call that got it wrong. */
export function readChatList(
  { id, load, title, description }: ChatListRegistration,
  scope: string,
  path: string,
  readRevision: () => string = () => '',
): RegisteredChatList {
  const name = typeof title === 'string' ? plainWords(title, TITLE_CHARS) : ''
  if (
    !/^[a-z][a-z0-9-]*$/.test(id) ||
    name === '' ||
    typeof load !== 'function'
  ) {
    throw new Error(
      'chat.registerList: a kebab-case id, a title and load() are required',
    )
  }
  return {
    id,
    title: name,
    load,
    description:
      typeof description === 'string'
        ? plainWords(description, DESCRIPTION_CHARS)
        : undefined,
    key: `${scope}/${id}`,
    scope,
    path,
    revision: readRevision(),
    readRevision,
  }
}

export function offerChatList(list: RegisteredChatList): () => void {
  // Not by the entry itself: new code of a module makes a new one of it.
  const mine = (entry: RegisteredChatList) =>
    entry.key === list.key && entry.load === list.load
  setRegistrations([...registrations, list])
  return () => {
    if (registrations.some(mine))
      setRegistrations(registrations.filter((entry) => !mine(entry)))
  }
}

/** A module of the scope has new code: its lists load again. */
export function refreshChatLists(scope: string): void {
  if (!registrations.some((list) => list.scope === scope)) return
  setRegistrations(
    registrations.map((list) =>
      list.scope === scope ? { ...list, revision: list.readRevision() } : list,
    ),
  )
}

export function offeredChatLists(): readonly RegisteredChatList[] {
  return offered
}

export function useChatLists(): readonly RegisteredChatList[] {
  return useSyncExternalStore(
    subscribe,
    () => offered,
    () => offered,
  )
}

/** The choice of this visit, only where the browser keeps nothing. */
let unsaved: string | null = null
/** The list to come back to from the ADE's own. */
const LAST_KEY = 'iii-chat-list-part-last'

function read(name: string): string | null {
  try {
    return localStorage.getItem(name)
  } catch {
    return null
  }
}

export function chosenChatList(): string {
  return unsaved ?? read(LIST_KEY) ?? BUILT_IN_PART
}

export function chooseChatList(key: string): void {
  const before = chosenChatList()
  try {
    if (before !== BUILT_IN_PART) localStorage.setItem(LAST_KEY, before)
    if (key === BUILT_IN_PART) localStorage.removeItem(LIST_KEY)
    else localStorage.setItem(LIST_KEY, key)
    unsaved = null
  } catch {
    unsaved = key
  }
  clearPartMarks(key)
  emit()
}

/**
 * The way back: the ADE's own list, and from there the one chosen before, if
 * it is still offered. Answers whether there was one to switch to.
 */
export function swapChatList(): boolean {
  if (chosenChatList() !== BUILT_IN_PART) {
    chooseChatList(BUILT_IN_PART)
    return true
  }
  const last = read(LAST_KEY)
  if (!last || !offered.some((list) => list.key === last)) return false
  chooseChatList(last)
  return true
}

export function useChosenChatList(): string {
  return useSyncExternalStore(subscribe, chosenChatList, () => BUILT_IN_PART)
}

/** This page load, so two tabs starting at once don't share a mark. */
const TAB = Math.random().toString(36).slice(2)
let marks = 0

/**
 * A part that never comes back from drawing leaves no error to catch. So each
 * start leaves a mark that goes when it ends; an old mark of the same code
 * found by a later visit means the ADE's own list stands in.
 */
export function markPartStarting(
  key: string,
  revision: string,
): { renew: () => void; end: () => void } {
  const name = `${STARTING_KEY}:${key}:${TAB}:${++marks}`
  let ended = false
  const renew = () => {
    if (ended) return
    try {
      localStorage.setItem(name, JSON.stringify([Date.now(), revision]))
    } catch {
      // No mark, no guard.
    }
  }
  renew()
  return {
    renew,
    end() {
      ended = true
      forget((mark) => mark === name)
    },
  }
}

/** A draw of this tab came back, whole or with an error. */
export function markPartsDrawn(key: string): void {
  forget((mark) => mark.startsWith(`${STARTING_KEY}:${key}:${TAB}:`))
}

/** Forget every mark of a part: the person tries it again. */
export function clearPartMarks(key: string): void {
  forget((mark) => mark.startsWith(`${STARTING_KEY}:${key}:`))
}

function forget(which: (mark: string) => boolean): void {
  try {
    for (const name of Object.keys(localStorage))
      if (name.startsWith(`${STARTING_KEY}:`) && which(name))
        localStorage.removeItem(name)
  } catch {
    // Nothing was kept.
  }
}

export function partHung(
  key: string,
  revision: string,
  now = Date.now(),
): boolean {
  try {
    return Object.keys(localStorage)
      .filter((name) => name.startsWith(`${STARTING_KEY}:${key}:`))
      .some((name) => {
        const [at, of] = JSON.parse(localStorage.getItem(name) ?? '[]')
        return of === revision && now - at > HUNG_AFTER_MS
      })
  } catch {
    return false
  }
}

if (typeof window !== 'undefined') {
  // Leaving the page in the middle of a start is no hang: a page that hangs
  // doesn't get here.
  window.addEventListener('pagehide', () =>
    forget((mark) => mark.includes(`:${TAB}:`)),
  )
}

/** The rows of the command palette: they work whatever the list shows. */
export function chatListCommands(
  offered: readonly RegisteredChatList[],
): PageCommand[] {
  if (offered.length === 0) return []
  const keywords = ['sidebar', 'conversations', 'layout', 'switch']
  return [
    {
      id: 'chat-list-own',
      title: "Chat list: the ADE's own",
      detail: 'How your chats are listed, in this browser',
      keywords,
      enabled: () => chosenChatList() !== BUILT_IN_PART,
      run: () => chooseChatList(BUILT_IN_PART),
    },
    ...offered.map((list) => ({
      id: `chat-list-${list.key}`,
      title: `Chat list: ${list.title}`,
      detail: `From ${list.path}`,
      keywords,
      enabled: () => chosenChatList() !== list.key,
      run: () => chooseChatList(list.key),
    })),
  ]
}

/**
 * The ways to another list that need nothing of the list on screen: the
 * palette's rows, and the way back on its key, heard at the window before
 * anything on the page. Mounted once, by `App`.
 */
export function useChatListSwitch(): void {
  const offered = useChatLists()
  useEffect(
    () =>
      registerPageCommands({
        pageId: 'chat',
        source: 'worker',
        commands: chatListCommands(offered),
      }),
    [offered],
  )
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.repeat || !matchesKeybinding('chat.ownList', event)) return
      // With no other list the key stays the page's.
      if (!swapChatList()) return
      event.preventDefault()
      event.stopImmediatePropagation()
    }
    window.addEventListener('keydown', onKeyDown, { capture: true })
    return () =>
      window.removeEventListener('keydown', onKeyDown, { capture: true })
  }, [])
}
