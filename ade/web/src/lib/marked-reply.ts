import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import type { Message } from '@/types/chat'
import type { SelectionActionProps } from '@/types/injectable-ui'

/**
 * The words of a reply on the page, looked up each time: a row that is
 * scrolled away leaves the page and comes back as another element.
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

/**
 * The finished reply `range` lies wholly in, as a worker's selection action
 * gets it; undefined for a mark in anything else, or in more than one text.
 */
export function markedReply(
  range: Range,
  messages: readonly Message[],
): SelectionActionProps | undefined {
  const start = range.startContainer
  const prose = (
    start instanceof Element ? start : start.parentElement
  )?.closest<HTMLElement>('[data-reply-prose]')
  const sessionId = prose?.closest<HTMLElement>('[data-chat-session-id]')
    ?.dataset.chatSessionId
  const message = messages.find(({ id }) => id === prose?.dataset.replyProse)
  if (
    !prose ||
    !sessionId ||
    message?.role !== 'assistant' ||
    !message.content ||
    // Still being written out: `text` is ahead of what is drawn.
    prose.querySelector('[data-streaming]')
  ) {
    return undefined
  }
  const marked = range.cloneRange()
  if (!prose.contains(range.endContainer)) {
    // A triple click on the last paragraph ends at the start of what follows.
    const rest = range.cloneRange()
    rest.setStartAfter(prose)
    if (rest.toString().trim()) return undefined
    marked.setEnd(prose, prose.childNodes.length)
  }
  const { id: textId, content: text } = message
  return {
    sessionId,
    messageId: entryIdOfMessage(textId),
    textId,
    text,
    element: () => drawnReply(sessionId, textId),
    range: marked,
  }
}
