/** As long as a click can still be the second one of a double click on Send. */
const MEANT_FOR_SEND_MS = 500

let clicked = { chat: '', at: Number.NEGATIVE_INFINITY }

/** A click of the pointer; one that a key makes has no `detail`. */
type Click = Pick<MouseEvent, 'detail'>

/** Call it when Send is clicked. Kept for the chat, not in the button: the first message of a
 *  new chat can bring a new composer. */
export function sendClicked({ detail }: Click, chat = ''): void {
  if (detail > 0) clicked = { chat, at: performance.now() }
}

/**
 * Whether a click on Stop was still meant for Send. Stop takes Send's place the moment the
 * box is empty, so the second click of a double click would stop the turn the first one
 * started. A key always stops.
 */
export function isForSend({ detail }: Click, chat = ''): boolean {
  return (
    detail > 0 &&
    clicked.chat === chat &&
    performance.now() - clicked.at < MEANT_FOR_SEND_MS
  )
}
