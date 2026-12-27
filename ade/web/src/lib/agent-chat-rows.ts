import { loadConversationListView } from './conversation-view'
import type { IiiClient } from './iii-client'
import {
  type AgentRowChange,
  arrangedSidebarRowLayout,
  parseAgentRowChange,
  writtenSidebarRowLayout,
} from './sidebar-row-arrange'
import {
  lastAgentRowChange,
  readSidebarRowLayout,
  takeAgentRows,
} from './sidebar-row-layout-store'

type Client = Pick<IiiClient, 'call'>

/** What an agent wants to change right now. */
export async function readAgentRowChange(
  client: Client,
): Promise<AgentRowChange | null> {
  const answer = await client.call<{ change?: unknown }>(
    'ade::chat-rows::read',
    {},
  )
  return parseAgentRowChange(answer.change)
}

/**
 * Arrange the rows as an agent asked, if this window has its chat open. The
 * window says so first: only if the agent still waits for an answer do the
 * rows change, so what the agent tells the person is what happened. The
 * browser's other tabs follow, as when the person arranges them.
 */
export async function showAgentRowChange(
  change: AgentRowChange,
  hasChat: (id: string) => boolean,
  client: Client,
): Promise<void> {
  // Each ring brings the last change again.
  const isTaken = () => lastAgentRowChange() === change.id
  if (isTaken() || !hasChat(change.sessionId)) return
  const before = readSidebarRowLayout()
  const next = arrangedSidebarRowLayout(before, change)
  const { ok } = await client.call<{ ok: boolean }>('ade::chat-rows::shown', {
    change: change.id,
    arrangement: writtenSidebarRowLayout(next),
    changed: next !== before,
    compact: loadConversationListView().rows === 'compact',
  })
  // Another tab may have taken it meanwhile, and the person undone it there.
  if (!ok || isTaken()) return
  // From what is there now: the person may have moved something meanwhile.
  takeAgentRows(
    change.id,
    arrangedSidebarRowLayout(readSidebarRowLayout(), change),
  )
}
