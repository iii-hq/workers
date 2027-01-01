import type { Host } from './index.js'

/**
 * Show the chat `sessionId` and send `text` in it, the way a click that IS
 * the decision to send does. Waits for a chat that is just opening. `false`
 * when it could not be handed over (the chat did not open, or the console is
 * too old): nothing was sent then, and the page says so.
 * Asked again for the same text while the chat opens, it is handed over once.
 * `true` is not a receipt: a chat that still loads sends it when it has.
 */
export declare function sendInChat(
  chat: Host['chat'] | undefined,
  message: { sessionId: string; text: string },
): Promise<boolean>
