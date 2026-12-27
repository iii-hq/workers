import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import { useExtReplyActions } from '@/lib/ui-slots'
import type { AssistantMessage } from '@/types/chat'

/**
 * The words of a reply on the page, asked for by name: whoever reads them
 * aloud goes on after the row has left the page and come back as another one.
 */
function drawnReply(sessionId: string, messageId: string): HTMLElement | null {
  const drawn = Array.from(
    document.querySelectorAll<HTMLElement>('[data-reply-prose]'),
  ).filter(
    (prose) =>
      prose.dataset.replyProse === messageId &&
      prose.closest<HTMLElement>('[data-chat-session-id]')?.dataset
        .chatSessionId === sessionId,
  )
  // The same chat can be open twice, one of them in a tab behind another.
  return (
    drawn.find((prose) => prose.checkVisibility?.({ visibilityProperty: true })) ??
    drawn[0] ??
    null
  )
}

/** The buttons workers put under a finished reply (`registerReplyAction`). */
export function ReplyActions({
  message,
  sessionId,
  onReveal,
}: {
  message: AssistantMessage
  sessionId: string
  onReveal?: (messageId: string) => void
}) {
  const actions = useExtReplyActions()
  return actions.map(({ id, render: Action }) => (
    <Action
      key={id}
      sessionId={sessionId}
      messageId={entryIdOfMessage(message.id)}
      text={message.content}
      element={() => drawnReply(sessionId, message.id)}
      reveal={() => onReveal?.(message.id)}
    />
  ))
}
