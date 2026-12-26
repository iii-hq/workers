/** How often, and how long, a chat that is just opening is asked again. */
const AGAIN_MS = 100
const OPENS_WITHIN_MS = 5000

/** What is on its way to a chat that is still opening. */
const onTheirWay = new Map()

/** See `chat.d.mts`. */
export function sendInChat(chat, { sessionId, text }) {
  const message = JSON.stringify([sessionId, text])
  let sent = onTheirWay.get(message)
  if (!sent) {
    sent = handOver(chat, sessionId, text).finally(() => onTheirWay.delete(message))
    onTheirWay.set(message, sent)
  }
  return sent
}

async function handOver(chat, sessionId, text) {
  if (!chat?.compose) return false
  const take = () => chat.compose({ sessionId, text, submit: true }) !== 'unavailable'
  // First to a chat that is open anywhere: showing it can close that one and
  // open another in its place.
  const taken = take()
  chat.selectConversation?.(sessionId)
  if (taken) return true
  // It mounts a moment after it is selected; until then its composer answers
  // `unavailable`, and takes nothing.
  for (let waited = 0; ; waited += AGAIN_MS) {
    if (take()) return true
    if (waited >= OPENS_WITHIN_MS) return false
    await new Promise((resolve) => setTimeout(resolve, AGAIN_MS))
  }
}
