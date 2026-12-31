import { loadConversationListView } from './conversation-view'
import type { IiiClient } from './iii-client'
import {
  type AgentRowChange,
  arrangeSidebarRows,
  parseAgentRowChange,
  writtenSidebarRowLayout,
} from './sidebar-row-arrange'
import {
  readSidebarRowLayout,
  takeAgentRows,
  takenAgentRowChanges,
} from './sidebar-row-layout-store'

type Client = Pick<IiiClient, 'call'>

/** What agents want to change right now, the oldest first. */
export async function readAgentRowChanges(
  client: Client,
): Promise<AgentRowChange[] | null> {
  const { changes } = await client.call<{ changes?: unknown }>(
    'ade::chat-rows::read',
    {},
  )
  if (!Array.isArray(changes)) return null
  return changes.flatMap((one) => parseAgentRowChange(one) ?? [])
}

/** Take one after the other what this browser hasn't taken yet: each ring brings
 *  the changes of the last seconds again. */
export async function showAgentRowChanges(
  changes: AgentRowChange[],
  hasChat: (id: string) => boolean,
  client: Client,
): Promise<void> {
  for (const change of changes)
    await showAgentRowChange(change, hasChat, client)
}

/**
 * Arrange the rows as an agent asked, if this window has its chat open. The
 * window says so first: only if the agent still waits for an answer do the
 * rows change, so what the agent tells the person is what happened. A change
 * that can't be done as asked is refused, and changes nothing. The browser's
 * other tabs follow, as when the person arranges them.
 */
async function showAgentRowChange(
  change: AgentRowChange,
  hasChat: (id: string) => boolean,
  client: Client,
): Promise<void> {
  const isTaken = () => takenAgentRowChanges().includes(change.id)
  if (isTaken() || !hasChat(change.sessionId)) return
  const before = readSidebarRowLayout()
  const { layout, unplaced } = arrangeSidebarRows(before, change)
  const next = unplaced ? before : layout
  const { ok } = await client.call<{ ok: boolean }>('ade::chat-rows::shown', {
    change: change.id,
    arrangement: writtenSidebarRowLayout(next),
    changed: next !== before,
    compact: loadConversationListView().rows === 'compact',
    unplaced,
  })
  if (unplaced) return
  // Another tab may have taken it meanwhile, and the person undone it there.
  if (!ok || isTaken()) return
  // From what is there now: the person may have moved something meanwhile.
  takeAgentRows(
    change.id,
    arrangeSidebarRows(readSidebarRowLayout(), change).layout,
  )
}
