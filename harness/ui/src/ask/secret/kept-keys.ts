import { chatOf } from './SecretRequestParts'

/**
 * Keys the person pasted into this chat and kept out of the message. The
 * console holds them in the page, so the card asks there: an event goes up
 * through the chat, and its message box answers. A console that doesn't know
 * the event leaves the fields empty. ade/web/src/lib/pasted-keys/card.ts is
 * the other half, and kept-keys.json is what both are tested against.
 */
export const SECRET_CARD_EVENT = 'iii:secret-card'
/** Comes on the chat's pane when it may hold a key it didn't before. */
export const KEPT_KEYS_EVENT = 'iii:kept-keys'

type CardState = { state: 'open'; fill: (values: Readonly<Record<string, string>>) => void } | { state: 'saved' }

export function tellChat(
  card: Element | null,
  detail: { sessionId: string; names: readonly string[] } & CardState,
): void {
  if (detail.names.length === 0) return
  card?.dispatchEvent(new CustomEvent(SECRET_CARD_EVENT, { bubbles: true, detail }))
}

export function onKeptKeys(card: Element | null, listener: () => void): () => void {
  const chat = chatOf(card)
  chat?.addEventListener(KEPT_KEYS_EVENT, listener)
  return () => chat?.removeEventListener(KEPT_KEYS_EVENT, listener)
}
