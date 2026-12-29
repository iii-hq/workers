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
import type { ChatPanels } from '@/lib/chat-panels'
import type { PartOf } from '@/lib/session-parents'
import {
  isValidScreen,
  type TabScreen,
  type WorkspaceLayoutDocument,
} from '@/lib/workspace-tabs'

export type ClosedPages = Readonly<Record<string, readonly TabScreen[]>>

const CLOSED_PAGES_KEY = 'chatClosedPages'
/** As many chats as have panels (`MAX_CHATS_WITH_PANELS`). */
const MAX_CHATS = 300
/** As far up as `crates/calling-chat` looks. */
const MAX_PARENTS = 8

export function parseClosedPages(layout: WorkspaceLayoutDocument): ClosedPages {
  const raw = layout[CLOSED_PAGES_KEY]
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return {}
  return Object.fromEntries(
    Object.entries(raw).flatMap(([chatId, pages]) => {
      const kept = Array.isArray(pages) ? pages.filter(isValidScreen) : []
      return kept.length > 0 ? [[chatId, kept]] : []
    }),
  )
}

export function withClosedPages(
  layout: WorkspaceLayoutDocument,
  closed: ClosedPages,
): WorkspaceLayoutDocument {
  // The chats closed last stay.
  const kept = Object.entries(closed).slice(-MAX_CHATS)
  return { ...layout, [CLOSED_PAGES_KEY]: Object.fromEntries(kept) }
}

/** `closed` with `pages` closed beside `chatId`; the same object when they
    were already. */
export function withPagesClosed(
  closed: ClosedPages,
  chatId: string,
  pages: readonly TabScreen[],
): ClosedPages {
  const { [chatId]: before = [], ...rest } = closed
  const added = pages.filter((page) => !before.includes(page))
  if (added.length === 0) return closed
  return { ...rest, [chatId]: [...before, ...added] }
}

export function withPageBack(
  closed: ClosedPages,
  chatId: string,
  page: TabScreen,
): ClosedPages {
  const { [chatId]: before = [], ...rest } = closed
  if (!before.includes(page)) return closed
  const left = before.filter((candidate) => candidate !== page)
  return left.length > 0 ? { ...rest, [chatId]: left } : rest
}

/** A page closed beside a chat that one of its parts still has open. */
export interface PageElsewhere {
  page: TabScreen
  /** The sub-agent or side chat that has it. */
  owner: string
}

function isPartOf(id: string, chatId: string, partOf: PartOf): boolean {
  let parent = partOf(id)?.parent
  for (let up = 0; parent !== undefined && up < MAX_PARENTS; up += 1) {
    if (parent === chatId) return true
    parent = partOf(parent)?.parent
  }
  return false
}

/** Each page once, with the one that would be shown if it were brought back. */
export function pagesElsewhere(
  chatId: string,
  closed: ClosedPages,
  panels: ChatPanels,
  partOf: PartOf,
): PageElsewhere[] {
  const pages = closed[chatId]
  if (!pages) return []
  const parts = Object.keys(panels)
    .filter((id) => isPartOf(id, chatId, partOf))
    .sort((a, b) => (partOf(a)?.since ?? 0) - (partOf(b)?.since ?? 0))
  return pages.flatMap((page) => {
    const owner = parts.find((id) =>
      panels[id].panels.some(
        (panel) =>
          panel.screen === page ||
          panel.tabs?.some((tab) => tab.screen === page),
      ),
    )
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
