/** What the card of a message from another conversation shows (`held_message` v1). */

export interface HeldText {
  /** Plain text, as it goes to the agent. */
  body: string
  /** `body` is all of it. */
  whole: boolean
  /** Characters of the whole message, where the harness counted them. */
  characters?: number
  /** It says that all of it is here, and counted others: some are drawn in another way, or not at all. */
  unseen?: boolean
}

export interface HeldMessageView extends HeldText {
  /** The conversation it came from, by the harness's word. */
  from: string
  folder?: string
  /** Only an explicit false qualifies the sender. */
  unverified: boolean
  reason?: string
  /** What else the same answer is for. `fromHere`: this chat's agent wrote it to the other one. */
  behind: (HeldText & { fromHere: boolean; unverified: boolean })[]
  waiting: 'listed' | 'unlisted' | 'unreadable'
}

const record = (value: unknown): Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : {}

const text = (value: unknown): string | undefined => (typeof value === 'string' && value.trim() ? value : undefined)

/** All of it only when the harness says so and its count agrees with what is here. */
function heldText({ body, complete, truncated, chars_total }: Record<string, unknown>): HeldText {
  const shown = typeof body === 'string' ? body : ''
  const here = complete === true && (truncated === undefined || truncated === false) && shown.trim() !== ''
  const counted = Number.isSafeInteger(chars_total)
  return {
    body: shown,
    whole: here && chars_total === shown.length,
    ...(counted ? { characters: chars_total as number } : {}),
    ...(here && counted && chars_total !== shown.length ? { unseen: true } : {}),
  }
}

/** `undefined` for a question about anything else. */
export function parseHeldMessage(value: unknown, deliverTo?: string): HeldMessageView | undefined {
  if (value == null) return undefined
  const held = record(value)
  const sender = record(held.sender)
  const folder = sender.folder === '[private]' ? sender.folder : (text(sender.folder_name) ?? text(sender.folder))
  const reason = text(held.reason_text)
  const behind = Array.isArray(held.behind) ? held.behind.map(record) : []
  const waiting = held.behind === undefined && deliverTo === 'harness::tell' ? 'unlisted' : 'listed'
  return {
    ...heldText(held),
    from: text(sender.name) ?? 'another conversation',
    ...(folder ? { folder } : {}),
    // Claude Code names a sender it did not find `unknown`: the name is only claimed.
    unverified: sender.verified === false || sender.where === 'unknown',
    ...(reason ? { reason } : {}),
    waiting: held.behind !== undefined && !Array.isArray(held.behind) ? 'unreadable' : waiting,
    behind: behind.map((row) => ({
      ...heldText(row),
      fromHere: row.from_here === true,
      unverified: row.verified === false,
    })),
  }
}

/** Every message supplied on the card must be readable. */
export const canBeRead = (held: HeldMessageView): boolean =>
  held.waiting !== 'unreadable' && held.whole && held.behind.every((row) => row.whole)

/** The labels of the answers that deliver nothing. */
export function declines(value: unknown): Set<string> {
  const { choices } = record(value)
  const rows = Array.isArray(choices) ? choices.map(record) : []
  return new Set(
    rows
      .filter((row) => row.kind === 'decline' && row.id === 'decline' && row.label === 'Decline')
      .map(() => 'Decline'),
  )
}
