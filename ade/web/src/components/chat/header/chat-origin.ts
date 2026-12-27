/**
 * After T3 Code's `resolveThreadOrigin` and `originLink` (apps/web/src/
 * components/ChatView.tsx at d43d9ad183e), with its words. Copyright (c) 2026
 * T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: read from iii's session metadata; no workflow runs, no
 * linked machines.
 */
import { sideChatOf } from '@/lib/chat-aside'
import { startedByChat } from '@/lib/started-by'
import type { Conversation } from '@/types/chat'

export interface ChatOrigin {
  kind: 'side-chat' | 'fork' | 'parent' | 'launched'
  sessionId: string
  /** What it was called when this was written down. */
  title?: string
}

/**
 * The chat this one came from. A fork copies its source's metadata, the
 * sub-agent link and `started_by` included, so `forkedFrom` is asked before
 * them: the fork of a sub-agent came from the sub-agent. A side chat is a
 * fork too, and belongs to its conversation.
 */
export function resolveChatOrigin(
  conversation: Pick<
    Conversation,
    'id' | 'sessionMetadata' | 'forkedFrom' | 'parentId'
  >,
): ChatOrigin | null {
  const side = sideChatOf(conversation)
  const started = startedByChat(conversation.sessionMetadata)
  const origin: ChatOrigin | null = side
    ? { kind: 'side-chat', sessionId: side }
    : conversation.forkedFrom
      ? { kind: 'fork', sessionId: conversation.forkedFrom }
      : conversation.parentId
        ? { kind: 'parent', sessionId: conversation.parentId }
        : started
          ? { kind: 'launched', ...started }
          : null
  return origin?.sessionId === conversation.id ? null : origin
}

/** How the two belong together: the crumb's tooltip and accessible name. */
export function chatOriginDescription(
  kind: ChatOrigin['kind'],
  title: string,
): string {
  if (kind === 'fork') return `Forked from ${title}`
  if (kind === 'launched') return `Started by ${title}`
  return `Open parent chat: ${title}`
}
