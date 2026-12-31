import type { ConvNode } from '@/lib/conversation-tree'
import { conversationThread } from '../conversation-thread'
import {
  resolveSidebarThreadStatus,
  ThreadTopStatusLabel,
} from '../thread-row/ThreadTopStatus'
import { mostUrgentChat } from './group-status'

/** What a folded group says of its chats, as their rows would. */
export function groupStatus({
  roots,
  finishedUnseen,
  seenFailures,
  iconOnly,
}: {
  /** For a heading whose name and buttons need the room. */
  iconOnly?: boolean
  roots: readonly ConvNode[]
  finishedUnseen: ReadonlySet<string> | undefined
  seenFailures: ReadonlySet<string> | undefined
}) {
  const chat = mostUrgentChat(roots, finishedUnseen, seenFailures)
  if (!chat) return null
  const thread = conversationThread(chat, {
    finishedUnseen: finishedUnseen?.has(chat.id),
  })
  const { status, topStatus } = resolveSidebarThreadStatus(thread)
  return topStatus ? (
    <ThreadTopStatusLabel
      topStatus={topStatus}
      status={status}
      thread={thread}
      iconOnly={iconOnly}
    />
  ) : null
}
