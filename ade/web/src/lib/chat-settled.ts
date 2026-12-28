/**
 * Whether a chat is settled: done, and still there. The engine keeps the mark
 * (`session::settle`) and takes it off itself when the chat goes on; what is
 * here only saves the wait for that, so nothing that works or asks is hidden.
 */
import { isChildSession } from '@/lib/archive-calls'
import { approvalHolds, mainChatOf, needsPerson } from '@/lib/chat-snooze'
import type { Conversation } from '@/types/chat'

/** `metadata.settled` of a main chat. */
export interface ChatSettled {
  /** When it was settled (epoch ms). */
  readonly at: number
}

export function settledIn(
  metadata: Readonly<Record<string, unknown>> | undefined,
): ChatSettled | undefined {
  const value = metadata?.settled as Partial<ChatSettled> | null | undefined
  return typeof value === 'object' &&
    value !== null &&
    typeof value.at === 'number'
    ? { at: value.at }
    : undefined
}

const asks = (chat: Conversation) =>
  chat.asksBelow !== undefined || needsPerson(chat)

/** The main chats that count as settled now, with when: none in which
 *  something still works or waits for the person, below it as well. */
export function settledChats(
  conversations: readonly Conversation[],
): ReadonlyMap<string, number> {
  const settled = new Map<string, number>()
  for (const chat of conversations)
    if (chat.settled) settled.set(chat.id, chat.settled.at)
  if (settled.size === 0) return settled
  const byId = new Map(conversations.map((c) => [c.id, c]))
  for (const chat of conversations)
    if (chat.status === 'working' || asks(chat))
      settled.delete(mainChatOf(chat, byId).id)
  return settled
}

/** The main chats in which something works, themselves or below. */
export function workingChats(
  conversations: readonly Conversation[],
): ReadonlySet<string> {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  return new Set(
    conversations
      .filter((c) => c.status === 'working')
      .map((c) => mainChatOf(c, byId).id),
  )
}

/** What a chat's controls say of it. */
export interface SettleView {
  /** `held`: it can't be settled now. `soon`: it was settled, and something in
   *  it still goes on. `note` says why. */
  state: 'open' | 'held' | 'soon' | 'settled'
  note?: string
}

/** The same for every place that offers it: the rows, the palette, the line
 *  above the message box. */
export function settleViews(
  conversations: readonly Conversation[],
  pinned: ReadonlySet<string>,
): (chat: Conversation) => SettleView {
  const settled = settledChats(conversations)
  const approvals = approvalHolds(conversations)
  const byId = new Map(conversations.map((c) => [c.id, c]))
  const asking = new Set(
    conversations.filter(asks).map((c) => mainChatOf(c, byId).id),
  )
  const holdOf = (chat: Conversation) => {
    if (pinned.has(chat.id)) return 'Unpin it first'
    if (approvals.has(chat.id)) return 'Needs your approval first'
    return asking.has(chat.id) ? 'It needs you first' : undefined
  }
  return (chat) => {
    if (isChildSession(chat))
      return { state: 'held', note: 'Goes with its main chat' }
    if (settled.has(chat.id)) return { state: 'settled' }
    if (chat.settled)
      return {
        state: 'soon',
        note: asking.has(chat.id)
          ? 'Settled, but it needs you'
          : 'Settles when it’s done',
      }
    const note = holdOf(chat)
    return note ? { state: 'held', note } : { state: 'open' }
  }
}

/** The main rows of the list that are settled, a side chat that stands alone
 *  with its main chat. A pinned one stays with the pins. */
export function settledRows(
  roots: readonly { conversation: Conversation }[],
  settled: ReadonlyMap<string, number>,
  byId: ReadonlyMap<string, Conversation>,
  pinned: ReadonlySet<string>,
): ReadonlyMap<string, number> {
  if (settled.size === 0) return settled
  const rows = new Map<string, number>()
  for (const { conversation } of roots) {
    const at = settled.get(mainChatOf(conversation, byId).id)
    if (at !== undefined && !pinned.has(conversation.id))
      rows.set(conversation.id, at)
  }
  return rows
}
