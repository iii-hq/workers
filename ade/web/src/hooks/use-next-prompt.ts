import { useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import {
  dismissNextPrompt,
  isFreshReply,
  isNextPromptDismissed,
  nextPromptAfter,
  onNextPromptDismissed,
  replyToFollow,
} from '@/lib/next-prompt'
import type { Conversation } from '@/types/chat'

/** A suggestion for the empty composer, and how to be rid of it. */
export interface NextPrompt {
  text: string
  dismiss: () => void
}

/**
 * The suggested next prompt of a chat on screen. `offered` is whether its
 * composer is free for one: no turn runs and nothing waits for an answer.
 */
export function useNextPrompt(
  conversation: Pick<Conversation, 'id' | 'messages'>,
  offered: boolean,
): NextPrompt | undefined {
  const { id, messages } = conversation
  const reply = offered ? replyToFollow({ messages }) : null
  const replyId = reply?.id ?? null
  const repliedAt = reply?.createdAt ?? 0
  const [found, setFound] = useState<{ replyId: string; text: string }>()
  useEffect(() => {
    if (replyId === null) return
    let current = true
    const ask = () => {
      if (document.hidden || !isFreshReply(repliedAt)) return
      document.removeEventListener('visibilitychange', ask)
      void nextPromptAfter(id, replyId).then((text) => {
        if (current && text !== null) setFound({ replyId, text })
      })
    }
    // Nobody looks at a hidden page, so nothing is spent on it.
    document.addEventListener('visibilitychange', ask)
    ask()
    return () => {
      current = false
      document.removeEventListener('visibilitychange', ask)
    }
  }, [id, replyId, repliedAt])
  const gone = () => replyId === null || isNextPromptDismissed(replyId)
  const dismissed = useSyncExternalStore(onNextPromptDismissed, gone, gone)
  return useMemo(
    () =>
      found && found.replyId === replyId && !dismissed
        ? { text: found.text, dismiss: () => dismissNextPrompt(found.replyId) }
        : undefined,
    [found, replyId, dismissed],
  )
}
