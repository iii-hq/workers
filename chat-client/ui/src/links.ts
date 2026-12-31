/** Links to a message or a conversation of the chat, as `message::link` makes them (src/links.rs). Both pages read them. */

export interface LinkTo {
  conversation?: string
  message?: string
  /** The message it answers, when only its thread has it. */
  thread?: string
}

/** Wherever the console runs: it is opened here, and nothing goes to that address. */
const PAGE = /^https?:\/\/[^\s#]+#\/worker\/chat-client\/chat-client\?context=([^\s&#]+)$/
const ID = /^[\w-]{1,80}$/

/** What a link asks for. Somebody else wrote it: only ids are taken from it. */
export function linkTo(context: unknown): LinkTo | null {
  if (!context || typeof context !== 'object') return null
  const to: LinkTo = {}
  for (const key of ['conversation', 'message', 'thread'] as const) {
    const id = (context as Record<string, unknown>)[key]
    if (typeof id === 'string' && ID.test(id)) to[key] = id
  }
  return to.message || to.conversation ? to : null
}

/** Where a link leads, or null when it is one of the web. */
export function readLink(href: string): LinkTo | null {
  const context = PAGE.exec(href)?.[1]
  if (!context) return null
  try {
    return linkTo(JSON.parse(decodeURIComponent(context)))
  } catch {
    return null
  }
}
