import { useEffect, useMemo, useState } from 'react'
import { isAwaitingAnswer } from '@/lib/chat-activity'
import { sideChatOf } from '@/lib/chat-aside'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import type { Conversation } from '@/types/chat'

/** The chat of every held call, open or not. A call's id is only its own
 *  within its chat, so both make the key. */
function useHeldCalls(): ReadonlyMap<string, string> {
  const ctx = useConversationsCtxOptional()
  const watch = ctx?.backend.watchApprovals
  const enabled = ctx?.approvalGateAvailable ?? false
  const connection = ctx?.connectionState
  const [held, setHeld] = useState<ReadonlyMap<string, string>>(new Map())
  // A new connection reads the held calls afresh: one may have been answered
  // while there was none.
  // biome-ignore lint/correctness/useExhaustiveDependencies: see above.
  useEffect(() => {
    setHeld(new Map())
    if (!watch || !enabled) return
    return watch(
      {
        sessionId: '',
        approvalGateAvailable: true,
        approvalSessionMatcher: () => true,
      },
      (event) => {
        const { sessionId, functionCallId } = event
        if (!sessionId || !functionCallId) return
        const key = `${sessionId}\n${functionCallId}`
        setHeld((current) => {
          const next = new Map(current)
          if (event.kind === 'fcall-start') next.set(key, sessionId)
          else next.delete(key)
          return next
        })
      },
    )
  }, [watch, enabled, connection])
  return held
}

export interface WaitingChats {
  /** The chats that stand still themselves, and every chat above them. */
  all: ReadonlySet<string>
  /** The main chats alone: where the person answers. */
  mains: ReadonlySet<string>
}

/** The chats that stand still until the person answers: a question or a held
 *  call. A sub-agent's and a side chat's count as their main chat's too. */
export function waitingChats(
  conversations: readonly Conversation[],
  held: Iterable<string>,
): WaitingChats {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  const waits = new Set([...held].filter((id) => byId.has(id)))
  for (const c of conversations) if (isAwaitingAnswer(c)) waits.add(c.id)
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

export function useWaitingForPerson(
  conversations: readonly Conversation[],
): WaitingChats {
  const held = useHeldCalls()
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
  return useMemo(
    () => keep(waitingChats(conversations, held.values())),
    [keep, conversations, held],
  )
}

function equal(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
  return a.size === b.size && [...a].every((id) => b.has(id))
}
