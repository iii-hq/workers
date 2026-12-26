/**
 * Transport for the server-persisted workspace layout — the tab strip, its
 * panes and the active-tab pointer.
 *
 * The layout is ephemeral per-instance state (it changes on every click), so
 * it does NOT live in the `console` configuration entry — whose YAML is meant
 * to be committed — but in `<data_dir>/workspace.json`, owned by the ADE
 * worker and exposed through `ade::workspace::get` / `set`
 * (`ade/src/functions/workspace.rs`). `data_dir` is the entry's `data_dir`
 * setting (default `data/ade`).
 *
 * The value is one JSON object shared by every browser pointing at this
 * engine. `set` replaces the WHOLE document, so writers must
 * read-modify-write (`hooks/lib/workspace-layout-writer.ts` serializes
 * that). Every write stamps the document's `revision`, and `set` refuses a
 * copy computed from an older one, so a write that lands between another
 * writer's read and write (an agent's `open`, another browser) is never
 * erased: that writer reads again and re-applies its change.
 *
 * When the ADE worker's functions are unavailable (an older worker, or
 * the engine is unreachable), reads resolve to `null` and the strip degrades
 * to its localStorage copy.
 *
 * A chat in its own window (`#/chat/<id>`) has a layout of its own, kept in
 * that window (`lib/chat-window-layout.ts`): there both functions stay away
 * from the engine's, so nothing opened beside the chat reaches the shared one.
 */

import { chatWindowSession } from '@/lib/chat-window-identity'
import {
  readChatWindowLayout,
  writeChatWindowLayout,
} from '@/lib/chat-window-layout'
import { getIiiClient } from '@/lib/iii-client'

export const WORKSPACE_GET_FUNCTION_ID = 'ade::workspace::get'
export const WORKSPACE_SET_FUNCTION_ID = 'ade::workspace::set'

/** The stored document: `tabs`, `activeTabId`, `activatedAt`, `activatedBy`, … */
export type WorkspaceLayoutValue = Record<string, unknown>

/** `set` refused a copy read before the layout's latest write. */
export const WORKSPACE_CONFLICT = 'WORKSPACE_CONFLICT'

/** The store's stamp on a document; one written before revisions reads 0. */
export function layoutRevision(value: WorkspaceLayoutValue): number {
  const revision = value.revision
  return typeof revision === 'number' &&
    Number.isSafeInteger(revision) &&
    revision >= 0
    ? revision
    : 0
}

/** Identify a missing worker function so reads can fall back without noisy warnings. */
function isUnavailable(err: unknown): boolean {
  const message = err instanceof Error ? err.message : String(err)
  return /function[_ ]not[_ ]found|not[_ ]found/i.test(message)
}

/**
 * Read the whole layout document. `null` means the ADE worker does not
 * expose the store — callers should fall back to the local copy rather than
 * erroring. An empty store answers `{}`.
 */
export async function fetchWorkspaceLayout(): Promise<WorkspaceLayoutValue | null> {
  const chatId = chatWindowSession()
  if (chatId !== null) return readChatWindowLayout(chatId)
  try {
    const client = await getIiiClient()
    const resp = await client.call<{ value?: unknown }>(
      WORKSPACE_GET_FUNCTION_ID,
      {},
    )
    const value = resp?.value
    return value && typeof value === 'object' && !Array.isArray(value)
      ? (value as WorkspaceLayoutValue)
      : {}
  } catch (err) {
    if (isUnavailable(err)) return null
    throw err instanceof Error ? err : new Error(String(err))
  }
}

/**
 * Replace the whole layout document, computed from `base`. Rejects with
 * `WORKSPACE_CONFLICT` when the stored layout has moved past `base`.
 */
export async function setWorkspaceLayout(
  value: WorkspaceLayoutValue,
  base: WorkspaceLayoutValue,
): Promise<void> {
  const chatId = chatWindowSession()
  if (chatId !== null) {
    writeChatWindowLayout(chatId, value)
    return
  }
  const client = await getIiiClient()
  await client.call(WORKSPACE_SET_FUNCTION_ID, {
    value,
    expected_revision: layoutRevision(base),
  })
}
