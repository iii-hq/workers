import { createContext, useContext, useState } from 'react'

/**
 * What a person opened or closed in a chat: a call, a thought, a batch. Kept
 * for as long as the page is, so it is as they left it when they come back
 * from another chat. A row nobody touched isn't in here and starts as a reload
 * would show it. Two panes with the same chat share it; what is open right now
 * is each pane's own.
 */
export type KeptOpen = Map<string, boolean>

/** Chats whose rows are remembered; the one looked at longest ago goes first. */
const MAX_CHATS = 100
const chats = new Map<string, KeptOpen>()

export function keptOpenIn(chat: string | undefined): KeptOpen {
  if (!chat) return new Map()
  const kept = chats.get(chat) ?? new Map<string, boolean>()
  chats.delete(chat)
  chats.set(chat, kept)
  if (chats.size > MAX_CHATS) {
    const oldest = chats.keys().next().value
    if (oldest !== undefined) chats.delete(oldest)
  }
  return kept
}

export const KeptOpenContext = createContext<KeptOpen | null>(null)

/** The provider's id where a call has one: a block's own id counts from the
 *  start of its entry, and a later read can leave out a thought before it. */
export const callKey = (call: { id: string; functionCallId?: string }) =>
  `call:${call.functionCallId ?? call.id}`

/**
 * Whether a row is open. `choose` is the person's, and kept; `set` is the
 * row's own doing. `chosen` tells whether the person ever chose, `foundOpen`
 * that the row came back open. A row of several calls has a key for each: older
 * ones can join it, and a chat opened again may have only its latest ones.
 */
export function useKeptOpen(
  keys: string | readonly string[],
  initial: boolean,
) {
  const kept = useContext(KeptOpenContext)
  const all = typeof keys === 'string' ? [keys] : keys
  const [found] = useState(() =>
    all.map((key) => kept?.get(key)).find((open) => open !== undefined),
  )
  const [open, set] = useState(found ?? initial)
  return {
    open,
    set,
    foundOpen: found === true,
    choose: (next: boolean) => {
      for (const key of all) kept?.set(key, next)
      set(next)
    },
    chosen: () => all.some((key) => kept?.has(key)),
  }
}
