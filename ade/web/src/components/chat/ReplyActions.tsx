import { useCallback } from 'react'
import { belongsToEntry, entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import { requestChatMessageFocus } from '@/lib/trace-links'
import { useExtReplyActions } from '@/lib/ui-slots'
import type { AssistantMessage } from '@/types/chat'

/** The Markdown each drawn reply was made from. */
const drawnFrom = new WeakMap<HTMLElement, string>()

/** Marks the element that holds the drawn words of a reply. */
export const replyProse = (textId: string, text: string) => ({
  'data-reply-prose': textId,
  ref: (element: HTMLElement | null) => {
    if (element) drawnFrom.set(element, text)
  },
})

/**
 * The words of a reply on the page, asked for by name: whoever reads them
 * aloud goes on after the row has left the page and come back as another one.
 * By its text and not only by its id: a chat that is read again can number the
 * texts of an entry anew, and the id would be another one's.
 */
function drawnReply(
  sessionId: string,
  messageId: string,
  textId: string,
  text: string,
): HTMLElement | null {
  const same = Array.from(
    document.querySelectorAll<HTMLElement>('[data-reply-prose]'),
  ).filter(
    (prose) =>
      belongsToEntry(prose.dataset.replyProse ?? '', messageId) &&
      drawnFrom.get(prose) === text &&
      prose.closest<HTMLElement>('[data-chat-session-id]')?.dataset
        .chatSessionId === sessionId,
  )
  // An entry can say the same twice.
  const named = same.filter((prose) => prose.dataset.replyProse === textId)
  const drawn = named.length > 0 ? named : same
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
    () => drawnReply(sessionId, messageId, textId, content),
    [sessionId, messageId, textId, content],
  )
  // The chat's own "go to message": it waits for the chat to be on the page.
  const reveal = useCallback(() => {
    requestChatMessageFocus({
      sessionId,
      entryId: messageId,
      text: { id: textId, content },
    })
  }, [sessionId, messageId, textId, content])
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
