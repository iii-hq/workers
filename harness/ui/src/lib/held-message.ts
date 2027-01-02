/** What the card of a message from another conversation shows (`held_message` v1). */

export interface HeldText {
  /** Plain text, as it goes to the agent. */
  body: string
  /** `body` is all of it. */
  whole: boolean
  /** Characters of the whole message, where the harness counted them. */
  characters?: number
}

export interface HeldMessageView extends HeldText {
  /** The conversation it came from, by the harness's word. */
  from: string
  folder?: string
  /** Whether the harness proved that this conversation wrote it. */
  verified: boolean
  reason?: string
  /** What else the same answer is for. `fromHere`: this chat's agent wrote it to the other one. */
  behind: (HeldText & { fromHere: boolean })[]
}

const record = (value: unknown): Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : {}

const text = (value: unknown): string | undefined => (typeof value === 'string' && value.trim() ? value : undefined)

/** All of it only when the harness says so and its count agrees with what is here. */
function heldText({ body, complete, truncated, chars_total }: Record<string, unknown>): HeldText {
  const shown = typeof body === 'string' ? body : ''
  return {
    body: shown,
    whole: complete === true && truncated !== true && shown.trim() !== '' && chars_total === shown.length,
    ...(Number.isSafeInteger(chars_total) ? { characters: chars_total as number } : {}),
  }
}

/** `undefined` for a question about anything else. */
export function parseHeldMessage(value: unknown): HeldMessageView | undefined {
  if (value == null) return undefined
  const held = record(value)
  const sender = record(held.sender)
  const folder = text(sender.folder_name) ?? text(sender.folder)
  const reason = text(held.reason_text)
  const behind = Array.isArray(held.behind) ? held.behind.map(record) : []
  return {
    ...heldText(held),
    from: text(sender.name) ?? 'another conversation',
    ...(folder ? { folder } : {}),
    verified: sender.verified === true,
    ...(reason ? { reason } : {}),
    behind: behind.map((row) => ({ ...heldText(row), fromHere: row.from_here === true })),
  }
}

/** Whether every word that an answer would deliver can be read. */
export const canBeRead = (held: HeldMessageView): boolean => held.whole && held.behind.every((row) => row.whole)

/** The labels of the answers that deliver nothing. */
export function declines(value: unknown): Set<string> {
  const { choices } = record(value)
  const rows = Array.isArray(choices) ? choices.map(record) : []
  return new Set(rows.filter((row) => row.kind === 'decline').flatMap((row) => text(row.label) ?? []))
}
