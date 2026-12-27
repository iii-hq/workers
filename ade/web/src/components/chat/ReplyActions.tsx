import { useCallback } from 'react'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import { requestChatMessageFocus } from '@/lib/trace-links'
import { useExtReplyActions } from '@/lib/ui-slots'
import type { AssistantMessage } from '@/types/chat'

/**
 * The words of a reply on the page, asked for by name: whoever reads them
 * aloud goes on after the row has left the page and come back as another one.
 */
function drawnReply(sessionId: string, textId: string): HTMLElement | null {
  const drawn = Array.from(
    document.querySelectorAll<HTMLElement>('[data-reply-prose]'),
  ).filter(
    (prose) =>
      prose.dataset.replyProse === textId &&
      prose.closest<HTMLElement>('[data-chat-session-id]')?.dataset
        .chatSessionId === sessionId,
  )
  // The same chat can be open twice, one of them in a tab behind another.
  return (
    drawn.find((prose) =>
      prose.checkVisibility?.({ visibilityProperty: true }),
    ) ??
    drawn[0] ??
    null
  )
}

/** The buttons workers put under a finished reply (`registerReplyAction`). */
export function ReplyActions({
  message,
  sessionId,
}: {
  message: AssistantMessage
  sessionId: string
}) {
  const actions = useExtReplyActions()
  const { id: textId, content } = message
  const messageId = entryIdOfMessage(textId)
  const element = useCallback(
    () => drawnReply(sessionId, textId),
    [sessionId, textId],
  )
  // The chat's own "go to message": it waits for the chat to be on the page.
  const reveal = useCallback(() => {
    requestChatMessageFocus({
      sessionId,
      entryId: messageId,
      messageId: textId,
    })
  }, [sessionId, messageId, textId])
  return actions.map(({ id, render: Action }) => (
    <Action
      key={id}
      sessionId={sessionId}
      messageId={messageId}
      textId={textId}
      text={content}
      element={element}
      reveal={reveal}
    />
  ))
}
