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

/**
 * A new chat's text is in its draft already. That a message had files is kept
 * here, once for each chat, with the draft as it is saved: a chat that no
 * column keeps has another id after the reload, and is known by that.
 */
const NEW_CHATS = `${KEY}new-chats`
interface LostFiles {
  chatId: string
  /** The whole draft. */
  text: string
}

/** For every message of the chat that waits: one without files after one that
    had some changes the draft. */
export function keepLostFiles(
  chatId: string,
  draft: string | undefined,
  hadFiles: boolean,
): void {
  const all = keptAnywhere<LostFiles>(NEW_CHATS)
  const others = all.filter((entry) => entry.chatId !== chatId)
  if (!hadFiles && others.length === all.length) return
  forget(NEW_CHATS)
  for (const entry of others) add(NEW_CHATS, entry)
  add<LostFiles>(NEW_CHATS, { chatId, text: draft ?? '' })
}

/** Whether messages that are back in this new chat's draft had files, once.
    `isKnown`: a chat that is still there takes its own. */
export function takeLostFiles(
  chatId: string,
  draft: string | undefined,
  isKnown: (chatId: string) => boolean,
): boolean {
  const all = keptAnywhere<LostFiles>(NEW_CHATS)
  const mine =
    all.find((entry) => entry.chatId === chatId) ??
    all.find(
      (entry) =>
        !isKnown(entry.chatId) && entry.text.trim() === (draft ?? '').trim(),
    )
  if (!mine) return false
  forget(NEW_CHATS)
  for (const entry of all) if (entry !== mine) add(NEW_CHATS, entry)
  return true
}
