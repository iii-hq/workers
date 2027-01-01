import { hideSideChats } from '@/lib/chat-aside'
import { loadArrangement } from '@/lib/chat-list-arrangement'
import { chatBeside } from '@/lib/chat-order'
import type { ChatMove } from '@/lib/chat-requests'
import type { Conversation } from '@/types/chat'

type Listed = Pick<Conversation, 'id' | 'parentId'>

/**
 * The order while no list is on screen, as in a narrow pane that shows a chat:
 * the list as it was last seen there, or else the main chats, newest first.
 */
export function orderWithoutList(
  seen: readonly string[] | null,
  conversations: readonly Conversation[],
): string[] {
  const archived = new Set(loadArrangement().archivedChats)
  const main = hideSideChats(conversations).filter(
    (c) => !c.draft && !c.parentId && !archived.has(c.id),
  )
  if (seen) {
    const there = new Set(main.map((c) => c.id))
    return seen.filter((id) => there.has(id))
  }
  return main.sort((a, b) => b.updatedAt - a.updatedAt).map((c) => c.id)
}

/** The row an open chat stands under: itself, or the main chat above it. */
function rowOf(
  id: string,
  conversations: readonly Listed[],
  order: readonly string[],
): string {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  const seen = new Set<string>()
  let at = id
  while (!order.includes(at) && !seen.has(at)) {
    seen.add(at)
    at = byId.get(at)?.parentId ?? at
  }
  return at
}

/**
 * The chat a move leads to, or null when there is none. Steps go round at
 * both ends; an open chat that is not in the list steps onto its first or
 * last chat, as in T3 Code.
 */
export function chatForMove(
  move: ChatMove,
  openId: string | null,
  order: readonly string[],
  conversations: readonly Listed[],
): string | null {
  if ('index' in move) return order[move.index] ?? null
  const from = openId === null ? null : rowOf(openId, conversations, order)
  if (from === null || !order.includes(from))
    return (move.step === 1 ? order[0] : order.at(-1)) ?? null
  return chatBeside(from, move.step, { wrap: true, order })
}
