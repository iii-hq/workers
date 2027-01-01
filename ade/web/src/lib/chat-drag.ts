/**
 * A chat on its way from the chat list into a chat's message box.
 *
 * The id travels under a type of its own and nothing else is set: a
 * `text/plain` beside it would land in any text field the row is dropped on.
 */

export const CHAT_DRAG_MIME = 'application/x-iii-chat'

/**
 * The chat being dragged. Until the drop the browser tells a target only the
 * types, and a chat has to know its own row to turn it away.
 */
let dragged: string | null = null

/** Put chat `id` on a drag that is starting. */
export function startChatDrag(transfer: DataTransfer, id: string): void {
  transfer.setData(CHAT_DRAG_MIME, id)
  dragged = id
  window.addEventListener(
    'dragend',
    () => {
      dragged = null
    },
    { capture: true, once: true },
  )
}

/** The chat being dragged; `null` when the drag began in another window. */
export function draggedChatId(): string | null {
  return dragged
}
