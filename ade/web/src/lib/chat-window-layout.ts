/**
 * The workspace layout of a chat's own window: one workspace that starts as
 * the chat alone. What is opened beside it (a file, a terminal, a side chat)
 * stays in this window, in its sessionStorage, and survives a reload.
 */

import {
  chatSessionScreen,
  parseWorkspaceTabs,
  type WorkspaceLayoutDocument,
} from '@/lib/workspace-tabs'

const KEY_PREFIX = 'iii-chat-window-layout:'
const TAB_ID = 'chat-window'

function startLayout(sessionId: string): WorkspaceLayoutDocument {
  return {
    tabs: [
      {
        id: TAB_ID,
        columns: 1,
        screens: [chatSessionScreen(sessionId)],
        paneIds: [`${TAB_ID}:chat`],
      },
    ],
    activeTabId: TAB_ID,
  }
}

/** Where the browser blocks storage, the layout lasts until a reload. */
const unstored = new Map<string, WorkspaceLayoutDocument>()

/** The stored layout, or the chat alone when there is none that shows it. */
export function readChatWindowLayout(
  sessionId: string,
): WorkspaceLayoutDocument {
  let stored: unknown = unstored.get(sessionId)
  try {
    const raw = window.sessionStorage.getItem(`${KEY_PREFIX}${sessionId}`)
    if (raw) stored = JSON.parse(raw)
  } catch {
    // Blocked or unreadable: what this page holds, else the start.
  }
  if (!stored || typeof stored !== 'object' || Array.isArray(stored))
    return startLayout(sessionId)
  const layout = stored as WorkspaceLayoutDocument
  const screen = chatSessionScreen(sessionId)
  return parseWorkspaceTabs(layout).some((tab) => tab.screens.includes(screen))
    ? layout
    : startLayout(sessionId)
}

export function writeChatWindowLayout(
  sessionId: string,
  layout: WorkspaceLayoutDocument,
): void {
  try {
    window.sessionStorage.setItem(
      `${KEY_PREFIX}${sessionId}`,
      JSON.stringify(layout),
    )
    unstored.delete(sessionId)
  } catch {
    unstored.set(sessionId, layout)
  }
}
