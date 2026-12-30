import { rowActivity } from '@/lib/chat-row-activity'
import { type RowStatus, rowStatus } from '@/lib/chat-row-status'
import type { ConvNode } from '@/lib/conversation-tree'
import type { Conversation } from '@/types/chat'

/**
 * From T3 Code (`HEADING_STATUS_RANK` of apps/web/src/components/sidebar/
 * SidebarThreadGroup.tsx at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the statuses of the console's rows, sub-agents counted, and a
 * failure that was looked at no longer.
 */
const RANK: Readonly<Record<RowStatus, number>> = {
  input: 0,
  approval: 1,
  action: 2,
  limited: 3,
  failed: 4,
  working: 5,
  waiting: 6,
  done: 7,
}

/** The chat with what a sub-agent of its asks, which may not be loaded. A
 *  question an agent goes on after (`asksBelow` 0) holds nothing. */
function withBelow(chat: Conversation): Conversation {
  if (!chat.asksBelow || chat.needsYou === 'approval') return chat
  const needsYou = chat.asksBelow === Infinity ? 'approval' : 'input'
  return { ...chat, needsYou }
}

function mostUrgent(
  nodes: readonly ConvNode[],
  finishedUnseen: ReadonlySet<string> | undefined,
  seenFailures: ReadonlySet<string> | undefined,
): { chat: Conversation; rank: number } | undefined {
  let best: { chat: Conversation; rank: number } | undefined
  const look = (node: ConvNode) => {
    const chat = withBelow(node.conversation)
    const status = rowStatus(
      rowActivity(chat, {
        depth: node.depth,
        finishedUnseen: finishedUnseen?.has(chat.id),
      }),
    )
    const seen = status === 'failed' && seenFailures?.has(chat.id)
    if (status && !seen && (!best || RANK[status] < best.rank))
      best = { chat, rank: RANK[status] }
    node.children.forEach(look)
  }
  nodes.forEach(look)
  return best
}

/**
 * The chat a folded group speaks for: the one whose status is most urgent, its
 * sub-agents counted. `undefined` when none has one, and the count stays.
 */
export const mostUrgentChat = (
  ...of: Parameters<typeof mostUrgent>
): Conversation | undefined => mostUrgent(...of)?.chat

/** Whether one of them stopped and waits for the person. */
export function someNeedPerson(
  nodes: readonly ConvNode[],
  seenFailures: ReadonlySet<string> | undefined,
): boolean {
  const most = mostUrgent(nodes, undefined, seenFailures)
  return most !== undefined && most.rank <= RANK.failed
}
