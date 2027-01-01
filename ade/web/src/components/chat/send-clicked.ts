/** As long as a click can still be the second one of a double click on Send. */
const MEANT_FOR_SEND_MS = 500

let clicked = { chat: '', at: Number.NEGATIVE_INFINITY }

/** A click of the pointer; one that a key makes has no `detail`. */
type Click = Pick<MouseEvent, 'detail' | 'timeStamp'>

/** Call it when Send is clicked. Kept for the chat, not in the button: the first message of a
 *  new chat can bring a new composer. */
export function sendClicked({ detail }: Click, chat = ''): void {
  if (detail > 0) clicked = { chat, at: performance.now() }
}

/**
 * Whether a click on Stop was still meant for Send. Stop takes Send's place the moment the
 * box is empty, so the second click of a double click would stop the turn the first one
 * started. A key always stops.
 *
 * A busy page gets round to both clicks late. Until Send was handled the person saw no Stop,
 * so what counts is when Stop was clicked after that, not when the page got to it.
 */
export function isForSend({ detail, timeStamp }: Click, chat = ''): boolean {
  return (
    detail > 0 &&
    clicked.chat === chat &&
    timeStamp - clicked.at < MEANT_FOR_SEND_MS
  )
}
