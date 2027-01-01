/**
 * Which tabs the strip shows, and which one the page is on, for the chat the
 * page belongs to.
 *
 * The strip shows the chat's own tabs, those of its sub-agents and side chats
 * among them, marked. Every other tab (another chat's, or
 * one no chat opened) is one click away under "All tabs". The page never
 * lands on such a tab by itself: only a person who picked it there, or a
 * caller that named it, gets it on screen.
 *
 * Without a chat (the standalone shell, an older console) every tab counts
 * as the page's own, which is how the page behaved before tabs knew chats.
 *
 * A console that has chats may not know yet which one is on screen: then no
 * tab is the chat's own (`UNKNOWN_CHAT`).
 */

import type { BrowserSessionInfo } from '../lib/browser'
import { type ChatPaths, isPartOf } from '../lib/chat-paths'

type Tab = Pick<BrowserSessionInfo, 'session_id' | 'conversation_id'> & {
  /** Opened by a sub-agent or a side chat of the page's chat. */
  part?: 'sub-agent' | 'side chat'
  /** What its chat is part of is not known yet. */
  unknown?: true
  /** Its chat was never sent, or is deleted. */
  gone?: true
}

export type ChatTab = BrowserSessionInfo & Pick<Tab, 'part' | 'unknown' | 'gone'>

/** The tabs, with those marked that a part of `chat` opened, or maybe did. */
export function withParts<T extends Tab>(
  tabs: readonly T[],
  chat: string | null,
  paths: ChatPaths,
): T[] {
  return tabs.map((tab) => {
    const from = tab.conversation_id
    if (!chat || !from || from === chat) return tab
    const path = paths.get(from)
    if (!path) return { ...tab, unknown: true }
    if (isPartOf(from, chat, paths)) return { ...tab, part: path.as ?? 'sub-agent' }
    return path.gone ? { ...tab, gone: true } : tab
  })
}

/** What a person last did with the strip while looking at one chat. */
export interface ChatPick {
  /** The tab they are on. */
  tab: string | null
  /** The last of the chat's own tabs they were on; the way back leads here. */
  own: string | null
  /** They opened "All tabs". */
  all: boolean
}

/** One pick per chat, oldest first; `''` is the page without a chat. */
export type ChatPicks = Readonly<Record<string, ChatPick>>

/** No tab's chat: the worker files none under an empty id. */
export const UNKNOWN_CHAT = ''

export const NO_PICK: ChatPick = { tab: null, own: null, all: false }

/** Chats whose pick is remembered; past this the oldest is forgotten. */
export const MAX_PICKS = 50

export function isOwnTab(tab: Tab, chat: string | null): boolean {
  return chat === null || tab.conversation_id === chat || tab.part !== undefined
}

const isPick = (value: unknown): value is ChatPick => {
  if (!value || typeof value !== 'object') return false
  const { tab, own, all } = value as Record<string, unknown>
  const id = (v: unknown) => v === null || typeof v === 'string'
  return id(tab) && id(own) && typeof all === 'boolean'
}

/** The stored picks. Before tabs knew chats the page stored one tab id. */
export function readPicks(stored: unknown): ChatPicks {
  if (typeof stored === 'string') return { '': { ...NO_PICK, tab: stored } }
  if (!stored || typeof stored !== 'object' || Array.isArray(stored)) return {}
  return Object.fromEntries(
    Object.entries(stored).filter((entry): entry is [string, ChatPick] => isPick(entry[1])),
  )
}

export function pickOf(picks: ChatPicks, chat: string | null): ChatPick {
  const key = chat ?? ''
  return Object.hasOwn(picks, key) ? picks[key] : NO_PICK
}

export function withPick(
  picks: ChatPicks,
  chat: string | null,
  pick: ChatPick,
): ChatPicks {
  const key = chat ?? ''
  const others = Object.entries(picks).filter(([id]) => id !== key)
  return Object.fromEntries([...others, [key, pick] as const].slice(-MAX_PICKS))
}

/** The pick's tab, as far as the list knows it. */
function pickedTab<T extends Tab>(pick: ChatPick, tabs: readonly T[]): T | null {
  return tabs.find((tab) => tab.session_id === pick.tab) ?? null
}

/** The chat's own tab the person is on, else the last one they were on, if it
 * is the chat's still: a side chat can be kept as a chat of its own. */
function lastOwn(pick: ChatPick, tabs: readonly Tab[], chat: string | null): string | null {
  const tab = pickedTab(pick, tabs)
  if (tab && isOwnTab(tab, chat)) return tab.session_id
  const last = tabs.find(({ session_id }) => session_id === pick.own)
  return last && !last.unknown && !isOwnTab(last, chat) ? null : pick.own
}

/** The person goes to tab `id`, which the list may not have yet. The view
 * on screen stays: another chat's tab is only ever shown among all tabs. */
export function choose(
  pick: ChatPick,
  id: string | null,
  tabs: readonly Tab[],
  chat: string | null,
): ChatPick {
  const from = pickedTab(pick, tabs)
  return {
    tab: id,
    own: lastOwn(pick, tabs, chat),
    all: pick.all || (from !== null && !isOwnTab(from, chat)),
  }
}

/** Tab `id` could not be closed, and `next` had taken over: back to it, unless
 * the person has gone elsewhere since. */
export function backTo(
  pick: ChatPick,
  id: string,
  next: string | null,
  tabs: readonly Tab[],
  chat: string | null,
): ChatPick {
  return pick.tab === next ? choose(pick, id, tabs, chat) : pick
}

/** "All tabs", or back to the chat's own and the one they were on there. */
export function showAllTabs(
  pick: ChatPick,
  all: boolean,
  tabs: readonly Tab[],
  chat: string | null,
): ChatPick {
  if (all) return { ...pick, all }
  const own = lastOwn(pick, tabs, chat)
  return { tab: own, own, all }
}

export interface ChatTabs<T extends Tab> {
  /** What the strip shows, in order. */
  strip: T[]
  /** `all` shows the chat's own tabs first, then the rest. */
  view: 'chat' | 'all'
  ownCount: number
  /** Tabs that are not this chat's, as far as that is known. */
  otherCount: number
  /** Those among them nobody can say yet whose they are. */
  unknownCount: number
  /** The tab the page is on; it may not be in the list yet (`pending`). */
  selectedId: string | null
  selected: T | null
  /** The tab on screen is not this chat's: the page must say so. */
  elsewhere: boolean
}

/**
 * The strip and the selection for `chat`. `pending` is a tab the page just
 * opened or a caller named (`heldTab`): it stays selected until the list has
 * it, so the page does not jump to another tab and back. `closing` is one it just closed: still listed for
 * a moment, and nothing to fall back to.
 */
export function chatTabs<T extends Tab>(
  tabs: readonly T[],
  chat: string | null,
  pick: ChatPick,
  pending: string | null = null,
  closing: string | null = null,
): ChatTabs<T> {
  const own = tabs.filter((tab) => isOwnTab(tab, chat))
  const others = tabs.filter((tab) => !isOwnTab(tab, chat))
  const picked = pickedTab(pick, tabs)
  const left = own.filter((tab) => tab.session_id !== closing)
  const waiting = picked === null && pick.tab !== null && pick.tab === pending
  const selected = waiting
    ? null
    : (picked ?? left.find((tab) => tab.session_id === pick.own) ?? left[0] ?? null)
  const elsewhere = selected !== null && !isOwnTab(selected, chat)
  const all = others.length > 0 && (pick.all || elsewhere)
  return {
    strip: all ? [...own, ...others] : own,
    view: all ? 'all' : 'chat',
    ownCount: own.length,
    otherCount: others.length,
    unknownCount: others.filter((tab) => tab.unknown).length,
    selectedId: waiting ? pick.tab : (selected?.session_id ?? null),
    selected,
    elsewhere,
  }
}

/** Where closing `id` lands: its right-hand neighbour in the strip on
 * screen, else the left one, the way every browser does it. One of the chat's
 * own tabs hands over to another of them only, or to the empty page. */
export function neighbourOf(
  strip: readonly Tab[],
  id: string,
  chat: string | null,
): string | null {
  const closed = strip.find((tab) => tab.session_id === id)
  if (!closed) return null
  const row = isOwnTab(closed, chat) ? strip.filter((tab) => isOwnTab(tab, chat)) : strip
  const index = row.indexOf(closed)
  return (row[index + 1] ?? row[index - 1])?.session_id ?? null
}

/** A tab the page goes to before the list has it. */
export interface PendingTab {
  id: string
  /** Named by a caller, which may be wrong: held only until the list that was
   * known then gives way to the next. Absent for a tab this page opened. */
  known?: readonly Tab[]
}

/** The tab to wait for, if any. */
export function heldTab(pending: PendingTab | null, tabs: readonly Tab[]): string | null {
  if (!pending || (pending.known && pending.known !== tabs)) return null
  return pending.id
}

/** Whether the page opens a first blank tab by itself: only a page without a
 * chat does. Switching to a chat that has no tab is no wish for one. */
export function opensFirstTab(chat: string | null, tabCount: number): boolean {
  return chat === null && tabCount === 0
}

/** Whose tab this is, when `chat` itself did not open it. */
export function originNote(
  tab: Tab,
  chat: string | null,
): string | null {
  if (tab.part) return `From a ${tab.part}`
  if (isOwnTab(tab, chat)) return null
  if (!tab.conversation_id) return 'Not opened from a chat'
  if (tab.gone) return 'From a chat that was deleted or never sent'
  return tab.unknown ? 'Which chat this is from is not known yet' : 'From another chat'
}
