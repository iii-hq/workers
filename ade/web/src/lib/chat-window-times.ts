/** How long the windows of a browser wait for each other. */

/** A chat's window that says nothing for so long is gone. */
export const ANSWER_MS = 2_000
/** One that is giving its chat back is asked again so often, until it has. */
export const ASK_AGAIN_MS = 1_000

/** A window only hinted at that says nothing for so long is not there. */
export const HINT_MS = 1_000
/** A window that has not shown its chat by then is given up. */
export const OPENING_MS = 30_000
export const OPENING_CHECK_MS = 500
