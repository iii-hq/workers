/**
 * Pages of a chat's sub-agents and side chats that somebody closed beside it.
 *
 * Their panels stand beside the chat as if they were its own
 * (`lib/chat-panels-view.ts`), each page once. So closing a page there used to
 * bring up the next one's copy, or take the page from the sub-agent. Closed
 * beside the chat now means closed beside the chat: whoever had it open keeps
 * it, and the chat says so (`components/chat/SubagentPages.tsx`).
 *
 * Kept in the layout document under a key of its own, by chat id: an older
 * console or worker leaves it as it is, and shows the pages as before.
 */

import { createContext } from 'react'
import { type ChatPanels, chatHasScreen } from '@/lib/chat-panels'
import type { PartOf } from '@/lib/session-parents'
import {
  isValidScreen,
  type TabScreen,
  type WorkspaceLayoutDocument,
} from '@/lib/workspace-tabs'

interface ClosedSet {
  /** When one was closed last, epoch ms: the longest unchanged leave first. */
  at: number
  pages: readonly TabScreen[]
}

/** By the chat they were closed beside. */
export type ClosedPages = Readonly<Record<string, ClosedSet>>

const CLOSED_PAGES_KEY = 'chatClosedPages'
/** As many chats as have panels (`MAX_CHATS_WITH_PANELS`). */
const MAX_CHATS = 300

export function parseClosedPages(layout: WorkspaceLayoutDocument): ClosedPages {
  const raw = layout[CLOSED_PAGES_KEY]
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return {}
  return Object.fromEntries(
    Object.entries(raw).flatMap(([chatId, set]) => {
      const { at, pages } = (set ?? {}) as Record<string, unknown>
      const kept = Array.isArray(pages) ? pages.filter(isValidScreen) : []
      if (kept.length === 0) return []
      return [[chatId, { at: typeof at === 'number' ? at : 0, pages: kept }]]
    }),
  )
}

export function withClosedPages(
  layout: WorkspaceLayoutDocument,
  closed: ClosedPages,
): WorkspaceLayoutDocument {
  const kept = Object.entries(closed)
    .sort(([, a], [, b]) => b.at - a.at)
    .slice(0, MAX_CHATS)
  return { ...layout, [CLOSED_PAGES_KEY]: Object.fromEntries(kept) }
}

/** `closed` with `pages` closed beside `chatId`; the same object when they
    were already. */
export function withPagesClosed(
  closed: ClosedPages,
  chatId: string,
  pages: readonly TabScreen[],
  now: () => number = Date.now,
): ClosedPages {
  const before = closed[chatId]?.pages ?? []
  const added = pages.filter((page) => !before.includes(page))
  if (added.length === 0) return closed
  return { ...closed, [chatId]: { at: now(), pages: [...before, ...added] } }
}

export function withPageBack(
  closed: ClosedPages,
  chatId: string,
  page: TabScreen,
): ClosedPages {
  const { [chatId]: before, ...rest } = closed
  if (!before?.pages.includes(page)) return closed
  const pages = before.pages.filter((candidate) => candidate !== page)
  return pages.length > 0 ? { ...rest, [chatId]: { ...before, pages } } : rest
}

/** A page closed beside a chat that one of its parts still has open. */
export interface PageElsewhere {
  page: TabScreen
  /** The sub-agent or side chat that has it. */
  owner: string
}

/** What bringing back would show beside `chatId`: each page once, with the one
    it would be shown for. */
export function pagesElsewhere(
  chatId: string,
  closed: ClosedPages,
  panels: ChatPanels,
  /** The chat on screen that another one's panels stand beside. */
  besideOf: (id: string) => string | undefined,
  partOf: PartOf,
): PageElsewhere[] {
  const pages = closed[chatId]?.pages
  if (!pages) return []
  const parts = Object.keys(panels)
    .filter((id) => id !== chatId && besideOf(id) === chatId)
    .sort((a, b) => (partOf(a)?.since ?? 0) - (partOf(b)?.since ?? 0))
  return pages.flatMap((page) => {
    // Its own copy stands there.
    if (chatHasScreen(panels, chatId, page)) return []
    const owner = parts.find((id) => chatHasScreen(panels, id, page))
    return owner === undefined ? [] : [{ page, owner }]
  })
}

export interface ClosedPagesActions {
  elsewhere: (chatId: string) => PageElsewhere[]
  bringBack: (chatId: string, page: TabScreen) => void
}

export const ClosedPagesContext = createContext<ClosedPagesActions>({
  elsewhere: () => [],
  bringBack: () => {},
})
