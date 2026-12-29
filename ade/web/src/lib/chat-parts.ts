import { useEffect, useMemo, useSyncExternalStore } from 'react'
import { matchesKeybinding } from '@/lib/keybindings/registry'
import { registerPageCommands } from '@/lib/page-commands'
import { partEntries, readPartChoice } from '@/lib/part-entries'
import { createPartKind, type PartOffer } from '@/lib/parts/part-kind'
import type { ChatListRegistration, PageCommand } from '@/types/injectable-ui'

/**
 * Which part draws the chat list: the ADE's own, or one a worker offers
 * (`host.chat.registerList`). A worker only offers; the person chooses. An
 * offered part costs nothing until it is chosen: its code loads
 * then, not at startup.
 */

/** The ADE's own list. */
export const BUILT_IN_PART = 'ade:own'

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

export interface RegisteredChatList extends ChatListRegistration, PartOffer {
  scope: string
  path: string
  /** Names its code: the hashes of the script and of the scope's modules. */
  revision: string
  readRevision: () => string
}

/** The list to come back to from the ADE's own. */
const LAST_KEY = 'iii-chat-list-part-last'

export const chatLists = createPartKind<PartOffer | RegisteredChatList>({
  entry: partEntries.chatList,
  own: [{ key: BUILT_IN_PART, title: "The ADE's own" }],
  standard: BUILT_IN_PART,
  onChoose(key, before) {
    try {
      if (before !== BUILT_IN_PART) localStorage.setItem(LAST_KEY, before)
    } catch {
      // The key only knows this one then.
    }
    clearPartMarks(key)
  },
})

const isWorkers = (
  offer: PartOffer | RegisteredChatList,
): offer is RegisteredChatList => 'load' in offer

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
  const key = `${scope}/${id}`
  if (readPartChoice(key) === null)
    throw new Error(`chat.registerList: ${key} is too long to be kept`)
  return {
    id,
    title: name,
    load,
    description:
      typeof description === 'string'
        ? plainWords(description, DESCRIPTION_CHARS)
        : undefined,
    key,
    scope,
    path,
    revision: readRevision(),
    readRevision,
  }
}

export const offerChatList = (list: RegisteredChatList): (() => void) =>
  chatLists.offer(list)

/** A module of the scope has new code: its lists load again. */
export function refreshChatLists(scope: string): void {
  const mine = (offer: PartOffer | RegisteredChatList) =>
    isWorkers(offer) && offer.scope === scope
  if (!chatLists.view().offers.some(mine)) return
  chatLists.update((offer) =>
    isWorkers(offer) && offer.scope === scope
      ? { ...offer, revision: offer.readRevision() }
      : offer,
  )
}

/** What the workers offer, beside the ADE's own. */
export const offeredChatLists = (): readonly RegisteredChatList[] =>
  chatLists.view().offers.filter(isWorkers)

export function useChatLists(): readonly RegisteredChatList[] {
  const { offers } = useSyncExternalStore(
    chatLists.subscribe,
    chatLists.view,
    chatLists.view,
  )
  return useMemo(() => offers.filter(isWorkers), [offers])
}

function read(name: string): string | null {
  try {
    return localStorage.getItem(name)
  } catch {
    return null
  }
}

/** The list to draw here. */
export const chosenChatList = (): string => chatLists.view().wanted

/** The person's own choice, on this screen. */
export const chooseChatList = (key: string): void => chatLists.choose(key)

/**
 * The way back: the ADE's own list, and from there the one chosen before, if
 * it is still offered. Answers whether there was one to switch to.
 */
export function swapChatList(): boolean {
  if (offeredChatLists().length === 0) return false
  if (chosenChatList() !== BUILT_IN_PART) {
    chooseChatList(BUILT_IN_PART)
    return true
  }
  const last = read(LAST_KEY)
  if (!last || !offeredChatLists().some((list) => list.key === last))
    return false
  chooseChatList(last)
  return true
}

export function useChosenChatList(): string {
  return useSyncExternalStore(
    chatLists.subscribe,
    chosenChatList,
    () => BUILT_IN_PART,
  )
}

/** This page load, so two tabs starting at once don't share a mark. */
const TAB = Math.random().toString(36).slice(2)
let marks = 0
const markName = (key: string, place: string) =>
  `${STARTING_KEY}:${key}:${TAB}:${place}`

export interface PartMark {
  renew: () => void
  /** Takes it away until it is renewed. */
  rest: () => void
  /** Takes it away for good. */
  end: () => void
}

/**
 * A part that never comes back from drawing leaves no error to catch. So each
 * start leaves a mark that goes when it ends; an old mark of the same code
 * found by a later visit means the ADE's own list stands in. `place` names a
 * draw, which may begin more than once before it ends.
 */
export function markPartStarting(
  key: string,
  revision: string,
  place = String(++marks),
): PartMark {
  const name = markName(key, place)
  let ended = false
  const renew = () => {
    if (ended) return
    try {
      localStorage.setItem(name, JSON.stringify([Date.now(), revision]))
    } catch {
      // No mark, no guard.
    }
  }
  const rest = () => forget((mark) => mark === name)
  renew()
  return {
    renew,
    rest,
    end() {
      ended = true
      rest()
    },
  }
}

/**
 * Keeps the mark fresh while something is waited for, which a page that hangs
 * can't do. A tab out of sight is given too little time for that, so its mark
 * rests until the tab is back.
 */
export function keepMarkFresh({ renew, rest }: PartMark): () => void {
  const beat = () => (document.hidden ? rest() : renew())
  beat()
  const alive = setInterval(beat, 1_000)
  document.addEventListener('visibilitychange', beat)
  return () => {
    clearInterval(alive)
    document.removeEventListener('visibilitychange', beat)
  }
}

/** The draw in this place came back, whole or with an error. */
export function markPartDrawn(key: string, place: string): void {
  forget((mark) => mark === markName(key, place))
}

/** Which code of a list threw while it was drawn, on this page load. */
const threw = new Map<string, string>()

export const markPartThrew = (key: string, revision: string): void => {
  threw.set(key, revision)
}
export const partThrew = (key: string): string | undefined => threw.get(key)

/** Forget every mark of a part: the person tries it again. */
export function clearPartMarks(key: string): void {
  threw.delete(key)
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
      detail: 'How your chats are listed',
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
      // With no other list the press goes on to the page.
      if (!swapChatList()) return
      event.preventDefault()
      event.stopImmediatePropagation()
    }
    window.addEventListener('keydown', onKeyDown, { capture: true })
    return () =>
      window.removeEventListener('keydown', onKeyDown, { capture: true })
  }, [])
}
