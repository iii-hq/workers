/**
 * How a secret card in the transcript gets a key that was kept out of the
 * chat. The card is drawn by the harness worker, so the two meet in the page:
 * the card sends an event up through its chat, and that chat's composer
 * answers it. harness/ui/src/ask/secret/kept-keys.ts is the other half, and
 * kept-keys.json beside it is what both are tested against.
 */

export const SECRET_CARD_EVENT = 'iii:secret-card'
/** Sent on the chat's pane when it may hold a key it didn't before: an open card asks again. */
export const KEPT_KEYS_EVENT = 'iii:kept-keys'

export type SecretCardDetail = {
  /** The chat that asked. A copy of it shows the card too, but gets nothing. */
  readonly sessionId: string
  /** The names of the card's hidden fields. */
  readonly names: readonly string[]
} & (
  | {
      /** It can take values now: `fill` puts them into its empty fields. */
      readonly state: 'open'
      readonly fill: (values: Readonly<Record<string, string>>) => void
    }
  | { readonly state: 'saved' }
)

/**
 * Whether this chat's agent can open such a card: iii's own can, in a chat of
 * its own that may run the command, where the harness knows how and `secrets`
 * keeps a value for one use. `null` while the functions aren't known yet.
 */
export function canAskForSecrets(chat: {
  readonly ownHarness: boolean
  readonly side: boolean
  readonly onlyReads: boolean
  readonly functions: ReadonlyArray<{ readonly id: string }>
}): boolean | null {
  if (!chat.ownHarness || chat.side || chat.onlyReads) return false
  if (chat.functions.length === 0) return null
  return ['harness::ask::secret', 'secrets::once::set'].every((id) =>
    chat.functions.some((entry) => entry.id === id),
  )
}

export function isSecretCardDetail(value: unknown): value is SecretCardDetail {
  if (typeof value !== 'object' || value === null) return false
  const detail = value as Record<string, unknown>
  return (
    typeof detail.sessionId === 'string' &&
    Array.isArray(detail.names) &&
    detail.names.every((name) => typeof name === 'string') &&
    (detail.state === 'saved' ||
      (detail.state === 'open' && typeof detail.fill === 'function'))
  )
}

export function tellSecretCards(pane: Element | null | undefined): void {
  pane?.dispatchEvent(new CustomEvent(KEPT_KEYS_EVENT))
}

/** Around everything the harness worker draws (`ScopedExtension`). */
const HARNESS_SCOPE = '[data-iii-ui="harness"]'

/**
 * Hears the secret cards inside `pane`, and nothing else that sends this event
 * there: only the harness worker draws them. That keeps a mix-up out, not a
 * worker's script that means harm: all of them share the page.
 */
export function onSecretCard(
  pane: Element,
  listener: (detail: SecretCardDetail) => void,
): () => void {
  const hear = (event: Event) => {
    const from = event.target
    if (!(from instanceof Element) || !from.closest(HARNESS_SCOPE)) return
    const detail: unknown = event instanceof CustomEvent ? event.detail : null
    if (isSecretCardDetail(detail)) listener(detail)
  }
  pane.addEventListener(SECRET_CARD_EVENT, hear)
  return () => pane.removeEventListener(SECRET_CARD_EVENT, hear)
}
