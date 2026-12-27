/**
 * Ids of a copied layout. Pages keep what they have open under the id of their
 * pane (the IDE its terminals and files, the browser its page), so two windows
 * with the same ids would take those from each other. A copy gets ids of its
 * own, and what this window remembers by the old ones moves along.
 */

import {
  chatPaneKey,
  loadPaneChat,
  savePaneChat,
} from '@/lib/chat-pane-selection'
import {
  newPaneId,
  newTabId,
  parseWorkspaceTabs,
  tabPaneIds,
} from '@/lib/workspace-tabs'
import type { WorkspaceLayoutValue } from './workspace-layout'

/** What a window remembers by tab id in sessionStorage; a duplicated tab has it too. */
const REMEMBERED_BY_TAB = ['iii-workspace-active', 'iii-workspace-mobile-panel']

/** Every id under `value`: each object's `id`, and the `paneIds` lists. */
function collect(value: unknown, into: Set<string>): void {
  if (Array.isArray(value)) {
    for (const item of value) collect(item, into)
    return
  }
  if (!value || typeof value !== 'object') return
  for (const [key, item] of Object.entries(value)) {
    if (key === 'id' && typeof item === 'string') into.add(item)
    else if (key === 'paneIds' && Array.isArray(item))
      for (const id of item) typeof id === 'string' && into.add(id)
    else collect(item, into)
  }
}

/** `value` with each id replaced, wherever it stands: as a value or as a key. */
function replaced(value: unknown, ids: Map<string, string>): unknown {
  if (typeof value === 'string') return ids.get(value) ?? value
  if (Array.isArray(value)) return value.map((item) => replaced(item, ids))
  if (!value || typeof value !== 'object') return value
  return Object.fromEntries(
    Object.entries(value).map(([key, item]) => [
      ids.get(key) ?? key,
      replaced(item, ids),
    ]),
  )
}

export function withOwnIds(layout: WorkspaceLayoutValue): WorkspaceLayoutValue {
  const { chatDrafts, ...rest } = layout
  const before = parseWorkspaceTabs(layout)
  const found = new Set<string>()
  collect(rest, found)
  const ids = new Map([...found].map((id) => [id, newPaneId()]))
  for (const tab of before) ids.set(tab.id, newTabId())

  const own = replaced(rest, ids) as WorkspaceLayoutValue
  const after = parseWorkspaceTabs(own)
  before.forEach((tab, index) => {
    const copy = after[index]
    const panes = tabPaneIds(copy)
    tabPaneIds(tab).forEach((paneId, column) => {
      const chat = loadPaneChat(chatPaneKey(tab.id, paneId))
      if (chat) savePaneChat(chatPaneKey(copy.id, panes[column]), chat)
    })
  })
  for (const key of REMEMBERED_BY_TAB) {
    try {
      const raw = sessionStorage.getItem(key)
      if (raw)
        sessionStorage.setItem(
          key,
          JSON.stringify(replaced(JSON.parse(raw), ids)),
        )
    } catch {
      // Blocked or not ours to read: the copy starts on the layout's own tab.
    }
  }
  return chatDrafts === undefined ? own : { ...own, chatDrafts }
}
