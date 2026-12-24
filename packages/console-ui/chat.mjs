/** How often, and how long, a chat that is just opening is asked again. */
const AGAIN_MS = 100
const OPENS_WITHIN_MS = 5000

/** See `chat.d.mts`. */
export async function sendInChat(chat, { sessionId, text }) {
  if (!chat?.compose) return false
  chat.selectConversation?.(sessionId)
  // The chat mounts a moment after it is selected; until then its composer
  // answers `unavailable`, and takes nothing.
  for (let waited = 0; ; waited += AGAIN_MS) {
    if (chat.compose({ sessionId, text, submit: true }) !== 'unavailable') return true
    if (waited >= OPENS_WITHIN_MS) return false
    await new Promise((resolve) => setTimeout(resolve, AGAIN_MS))
  }
}
