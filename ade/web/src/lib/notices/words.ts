import type { Notice } from './harness'

/** What happened, in T3 Code's words. Nothing from the chat itself. */
export function noticeTitle({ kind, asks, chats }: Notice): string {
  switch (kind) {
    case 'needs-you':
      if (asks === 'approval') return 'Approval needed'
      return asks === 'input' ? 'Input needed' : 'A chat needs you'
    case 'failed':
      return 'Chat failed'
    case 'limit':
      return 'Usage limit reached'
    case 'done':
      return chats ? `${chats.length} chats completed` : 'Chat completed'
  }
}

/**
 * The chat's name for a notice, from this console's own list. The one place
 * that decides it: whatever hides names in the console hides them here. A
 * notice of the system also shows on a locked screen, so there the person
 * decides (`showNames`).
 */
export function noticeName(
  { session_id, chats }: Notice,
  conversations: readonly { id: string; title: string }[],
): string | undefined {
  if (chats) return undefined
  const title = conversations.find(({ id }) => id === session_id)?.title
  // One without a title goes by its id, which says nothing here.
  return title && title !== session_id ? title : undefined
}
