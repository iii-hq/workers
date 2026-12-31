import { useMemo, useState } from 'react'
import { useConversationsWithNeeds } from '@/hooks/use-needs-you'
import { isAwaitingAnswer } from '@/lib/chat-activity'
import { sideChatOf } from '@/lib/chat-aside'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import type { Conversation } from '@/types/chat'

export interface WaitingChats {
  /** The chats that need the person themselves, and every chat above them. */
  all: ReadonlySet<string>
  /** The main chats alone: where the person answers. */
  mains: ReadonlySet<string>
}

/** The chats that need the person, by the harness's own list for every agent
 *  (`needsYou`) and the word it leaves on a turn that ended on a question. A
 *  sub-agent's and a side chat's count as their main chat's too: the list
 *  knows a side chat's own session alone. */
export function waitingChats(
  conversations: readonly Conversation[],
): WaitingChats {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  const waits = conversations
    .filter((c) => c.needsYou !== undefined || isAwaitingAnswer(c))
    .map((c) => c.id)
  const all = new Set(waits)
  const mains = new Set<string>()
  for (const id of waits) {
    let chat = byId.get(id)
    const seen = new Set<string>()
    while (chat && !seen.has(chat.id)) {
      seen.add(chat.id)
      all.add(chat.id)
      const above = byId.get(chat.parentId ?? sideChatOf(chat) ?? '')
      if (!above) break
      chat = above
    }
    if (chat) mains.add(chat.id)
  }
  return { all, mains }
}

const NO_BACKEND = {}

export function useWaitingForPerson(
  conversations: Conversation[],
): WaitingChats {
  const backend = useConversationsCtxOptional()?.backend ?? NO_BACKEND
  const listed = useConversationsWithNeeds(conversations, backend, true)
  const [keep] = useState(() => {
    const none: ReadonlySet<string> = new Set()
    let last: WaitingChats = { all: none, mains: none }
    // The same sets while the same chats wait: a reply being written changes
    // the conversations with every word.
    return (next: WaitingChats) => {
      if (!equal(last.all, next.all) || !equal(last.mains, next.mains))
        last = next
      return last
    }
  })
  return useMemo(() => keep(waitingChats(listed)), [keep, listed])
}

function equal(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
  return a.size === b.size && [...a].every((id) => b.has(id))
}
