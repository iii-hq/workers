/**
 * How a page stood, kept per chat: its filters, its search, the tab it was on.
 * A page that belongs to a chat (`lib/chat-panels.ts`) leaves the screen with
 * it and is made anew when the chat is back; this is what it starts from.
 *
 * Only how it stood, never what it showed. What somebody typed into a search
 * or a filter is part of that and stays in this browser in plain text, as
 * unsent messages do; a page must not hand in passwords or keys.
 *
 * Each window keeps its own, over a reload. A window opened anew starts with
 * what was left last in any of them.
 */

const PREFIX = 'iii-panel-state:'
/** More than a page's choices ever take, twice over (`pages/TracesV2` keeps two
    sets); past it nothing is kept. */
const MAX_LENGTH = 16_000
/** Chats remembered per page; the longest unchanged go first. */
export const MAX_CHATS = 50

/** Null: the page every chat shows. */
type Chat = string | null

const pagePrefix = (page: string) => `${PREFIX}${encodeURIComponent(page)}:`
const keyOf = (page: string, chat: Chat) => pagePrefix(page) + (chat ?? '')

/** Reading the property itself throws where the browser blocks storage. */
function stores(): Storage[] {
  try {
    return [window.sessionStorage, window.localStorage]
  } catch {
    return []
  }
}

const keysOf = (store: Storage) =>
  Array.from({ length: store.length }, (_, index) => store.key(index) ?? '')

export function readPanelState<T>(
  page: string,
  chat: Chat,
  /** Undefined for what this page can't use: an older version may have left it. */
  parse: (value: unknown) => T | undefined,
): T | undefined {
  for (const store of stores()) {
    try {
      const kept = JSON.parse(store.getItem(keyOf(page, chat)) ?? 'null')
      const value = kept === null ? undefined : parse(kept.value)
      if (value !== undefined) return value
    } catch {
      // Damaged: as if nothing had been kept.
    }
  }
  return undefined
}

export function writePanelState(
  page: string,
  chat: Chat,
  value: unknown,
  now: number = Date.now(),
): void {
  const text = JSON.stringify({ at: now, value })
  const key = keyOf(page, chat)
  for (const store of stores()) {
    try {
      if (text.length > MAX_LENGTH) {
        store.removeItem(key)
        continue
      }
      const added = store.getItem(key) === null
      store.setItem(key, text)
      if (added) dropOldest(store, pagePrefix(page))
    } catch {
      // Full or blocked: the page goes on, and starts afresh next time. An
      // older state must not come back instead.
      try {
        store.removeItem(key)
      } catch {
        // Blocked altogether.
      }
    }
  }
}

function dropOldest(store: Storage, prefix: string): void {
  const kept = keysOf(store).filter((key) => key.startsWith(prefix))
  if (kept.length <= MAX_CHATS) return
  const at = (key: string): number => {
    try {
      return Number(JSON.parse(store.getItem(key) ?? '{}').at) || 0
    } catch {
      return 0
    }
  }
  const oldest = kept
    .map((key) => ({ key, at: at(key) }))
    .sort((a, b) => a.at - b.at)
  for (const { key } of oldest.slice(0, kept.length - MAX_CHATS))
    store.removeItem(key)
}

/** The chat is deleted: what its pages kept goes with it. */
export function forgetPanelStates(chat: string): void {
  for (const store of stores()) {
    try {
      // The page has no ":", a chat's id may.
      for (const key of keysOf(store))
        if (
          key.startsWith(PREFIX) &&
          key.slice(key.indexOf(':', PREFIX.length) + 1) === chat
        )
          store.removeItem(key)
    } catch {
      // Blocked: nothing was kept there.
    }
  }
}
