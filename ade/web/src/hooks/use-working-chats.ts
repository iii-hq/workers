import { useLayoutEffect, useMemo, useSyncExternalStore } from 'react'
import { buildConversationTree, type ConvNode } from '@/lib/conversation-tree'
import { askedBeside, workingInput, workingTracker } from '@/lib/working-chats'
import type { Conversation } from '@/types/chat'

const NONE: ReadonlyMap<string, number> = new Map()

/**
 * The main chats that stand in the Working section, each with its place. Give
 * it every chat, whatever the list filters: all lists of the page share it.
 * `all` has the side chats too, which only count when they ask.
 */
export function useWorkingChats(
  conversations: Conversation[],
  all: readonly Conversation[],
  enabled: boolean,
  /** Stands elsewhere whatever it does: pinned, snoozed, archived. */
  isElsewhere: (node: ConvNode) => boolean,
): ReadonlyMap<string, number> {
  const inputs = useMemo(() => {
    if (!enabled) return null
    const asked = askedBeside(conversations, all)
    return buildConversationTree(conversations).map((node) =>
      workingInput(node, isElsewhere(node), asked.has(node.conversation.id)),
    )
  }, [conversations, all, enabled, isElsewhere])
  // Before the paint: a chat that stopped would jump out for a frame.
  useLayoutEffect(() => {
    if (inputs) workingTracker.observe(inputs)
  }, [inputs])
  const working = useSyncExternalStore(
    workingTracker.subscribe,
    workingTracker.getSnapshot,
    () => NONE,
  )
  return enabled ? working : NONE
}
