/**
 * The text of a message that still waits for something before it is sent. It
 * has left the composer's draft and is not in the chat yet, so a page that goes
 * away meanwhile keeps it here, for the chat to take back.
 */
const KEY = 'iii-waiting-text:'

/** `work`; when the page goes away before it is done, `keep` is called. */
export async function keptOverReload(
  work: Promise<void>,
  keep: () => void,
): Promise<void> {
  // One that is only put aside comes back with the wait still going on.
  const onHide = (event: PageTransitionEvent) => {
    if (!event.persisted) keep()
  }
  window.addEventListener('pagehide', onHide)
  try {
    await work
  } finally {
    window.removeEventListener('pagehide', onHide)
  }
}

export interface WaitingText {
  text: string
  /** It had files: those are not kept. */
  files: boolean
}

function kept(chatId: string): WaitingText[] {
  const stored: unknown = JSON.parse(localStorage.getItem(KEY + chatId) ?? '[]')
  return Array.isArray(stored) ? stored : []
}

export function keepWaitingText(chatId: string, message: WaitingText): void {
  try {
    localStorage.setItem(
      KEY + chatId,
      JSON.stringify([...kept(chatId), message]),
    )
  } catch {
    /* best-effort */
  }
}

/**
 * What was kept for the chat, once, in the order it was sent. `draft` is what
 * its composer has: a text that stands there as it is was not cleared in time.
 */
export function takeWaitingText(
  chatId: string,
  draft: string | undefined,
): WaitingText | null {
  try {
    const messages = kept(chatId)
    if (messages.length === 0) return null
    localStorage.removeItem(KEY + chatId)
    const there = `\n\n${draft?.trim() ?? ''}\n\n`
    return {
      text: messages
        .map((message) => message.text.trim())
        .filter((text) => text && !there.includes(`\n\n${text}\n\n`))
        .join('\n\n'),
      files: messages.some((message) => message.files),
    }
  } catch {
    return null
  }
}
