/**
 * Which chat each chat column of this browser shows, and which of them the
 * person used last. The workspace draws a chat's panels beside it
 * (`lib/chat-panels.ts`), and a page opened now belongs to the chat used last.
 *
 * Per browser on purpose: the layout is shared, what you look at is not.
 */

import { useLayoutEffect, useSyncExternalStore } from 'react'
import { chatPaneKey, loadPaneChat } from '@/lib/chat-pane-selection'
import type { ShownChat, ShownChats } from '@/lib/chat-panels'
import { chatBeside } from '@/lib/chat-panels-view'
import { sessionPartOf } from '@/lib/session-parents'
import {
  isChatScreen,
  sessionIdForChatScreen,
  tabPaneIds,
  type WorkspaceTab,
} from '@/lib/workspace-tabs'

/** `null`: the column said that it shows no chat any more. */
const chatByPane = new Map<string, string | null>()
const listeners = new Set<() => void>()
let version = 0
let lastUsed: { tabId: string; paneId: string } | null = null

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function changed(): void {
  version += 1
  for (const listener of [...listeners]) listener()
}

/** Say which chat the column `paneKey` shows. */
export function setPaneChatShown(
  paneKey: string,
  chatId: string | null,
): void {
  if (chatByPane.get(paneKey) === chatId) return
  chatByPane.set(paneKey, chatId)
  changed()
}

/** A chat column reports its chat before the browser paints, so its panels
    change in the same frame as the conversation. */
export function useReportPaneChat(
  paneKey: string | undefined,
  chatId: string | null | undefined,
): void {
  useLayoutEffect(() => {
    // Before its first chat there is none because it is still loading.
    if (paneKey && (chatId || chatByPane.has(paneKey)))
      setPaneChatShown(paneKey, chatId || null)
  }, [paneKey, chatId])
}

/** Re-render when a chat column shows another chat, or another one is used. */
export function useChatsOnScreenVersion(): number {
  return useSyncExternalStore(
    subscribe,
    () => version,
    () => version,
  )
}

/** The chats a tab's own chat columns show in this browser. */
export function chatsShownIn(tab: WorkspaceTab): ShownChat[] {
  return tabPaneIds(tab).flatMap((paneId, index) => {
    const screen = tab.screens[index] ?? null
    if (screen === null || !isChatScreen(screen)) return []
    const key = chatPaneKey(tab.id, paneId)
    const said = chatByPane.get(key)
    const chatId =
      sessionIdForChatScreen(screen) ??
      (said === undefined ? loadPaneChat(key) : said)
    return chatId ? [{ paneId, chatId }] : []
  })
}

export function chatsShown(tabs: readonly WorkspaceTab[]): ShownChats {
  return Object.fromEntries(tabs.map((tab) => [tab.id, chatsShownIn(tab)]))
}

/** The chat on screen whose panel `paneId` is, its sub-agents' and side chats'
    panels included. None for a page every chat shows. */
export function chatOfPanel(
  tab: WorkspaceTab,
  paneId: string,
): ShownChat | undefined {
  const owner = tab.paneChats?.[paneId]
  return owner === undefined
    ? undefined
    : chatBeside(owner, chatsShownIn(tab), sessionPartOf())
}

/** The person pressed or focused a pane. Shared pages leave the last chat. */
export function notePaneUsed(tab: WorkspaceTab, paneId: string): void {
  const screen = tab.screens[tabPaneIds(tab).indexOf(paneId)] ?? null
  // A panel stands for its chat's column, which may show another chat later.
  const column =
    chatOfPanel(tab, paneId)?.paneId ??
    (screen !== null && isChatScreen(screen) ? paneId : undefined)
  if (!column) return
  if (lastUsed?.tabId === tab.id && lastUsed.paneId === column) return
  lastUsed = { tabId: tab.id, paneId: column }
  changed()
}

/** The chat a page opened in `tab` right now belongs to. */
export function askingChatIn(tab: WorkspaceTab | undefined): string | null {
  if (!tab) return null
  const shown = chatsShownIn(tab)
  if (lastUsed?.tabId === tab.id) {
    const { paneId } = lastUsed
    const used = shown.find((chat) => chat.paneId === paneId)
    if (used) return used.chatId
  }
  return shown[0]?.chatId ?? null
}

/** Test seam. */
export function resetChatsOnScreenForTest(): void {
  chatByPane.clear()
  lastUsed = null
  version += 1
}
