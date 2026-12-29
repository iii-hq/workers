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

/** Where it is kept. The second one takes over when the browser refuses to
    write to the first, whose space other drafts use too: it has its own, and
    outlives a reload of this tab. */
const stores = [() => localStorage, () => sessionStorage]

function kept<T extends { text: string }>(store: Storage, key: string): T[] {
  const stored: unknown = JSON.parse(store.getItem(key) ?? '[]')
  if (!Array.isArray(stored)) return []
  return stored.filter((entry) => typeof entry?.text === 'string')
}

/** Behind what is there: once something went to the second store, the next one
    follows it, or they would come back in another order. */
export function keepWaitingText(chatId: string, message: WaitingText): void {
  add(KEY + chatId, message)
}

function add<T extends { text: string }>(key: string, entry: T): void {
  const inSecond = keptIn(stores[1], key).length > 0
  for (const store of inSecond ? [...stores].reverse() : stores) {
    try {
      store().setItem(key, JSON.stringify([...kept(store(), key), entry]))
      return
    } catch {
      /* the next one */
    }
  }
}

function keptIn<T extends { text: string }>(
  store: () => Storage,
  key: string,
): T[] {
  try {
    return kept(store(), key)
  } catch {
    return []
  }
}

const keptAnywhere = <T extends { text: string }>(key: string) =>
  stores.flatMap((store) => keptIn<T>(store, key))

function forget(key: string): void {
  for (const store of stores) {
    try {
      store().removeItem(key)
    } catch {
      /* best-effort */
    }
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
  const messages = keptAnywhere<WaitingText>(KEY + chatId)
  if (messages.length === 0) return null
  forget(KEY + chatId)
  const there = `\n\n${draft?.trim() ?? ''}\n\n`
  return {
    text: messages
      .map((message) => message.text.trim())
      .filter((text) => text && !there.includes(`\n\n${text}\n\n`))
      .join('\n\n'),
    files: messages.some((message) => message.files),
  }
}
