/**
 * What the calls of a conversation said of tickets, for the message the Chat draws there. Pure: no `iii`.
 *
 * Only what a call answered goes into it: a conversation may be read by more people than the board.
 */

import type { Column, Ticket } from './api'
import { ticketOf } from './api'
import { statusLabel } from './format'

/** A ticket as a call answered it. */
export type Told = {
  id: string
  key: string
  title: string
  status: string
  assignee: string | null
  /** Null when the call didn't say. */
  criteria: { id: string; text: string; met: boolean }[] | null
  deleted: boolean
}

export function toldOf(ticket: Ticket | null, whole = true): Told | null {
  if (!ticket) return null
  const { id, key, title, status, assignee, deleted_at } = ticket
  const criteria = ticket.criteria.map((c) => ({ id: c.id, text: c.text, met: c.met }))
  return {
    id,
    key,
    title,
    status,
    assignee: assignee ?? null,
    criteria: whole ? criteria : null,
    deleted: !!deleted_at,
  }
}

/** Of the answer of `ticket::create` or `ticket::move`; a compact one has no criteria. */
export function toldBy(output: unknown): Told | null {
  const raw = output as { criteria?: unknown } | null
  return toldOf(ticketOf(output), Array.isArray(raw?.criteria))
}

/** The columns a board starts with, until it said which it has. */
export const USUAL: Column[] = [
  { id: 'todo', label: 'To do' },
  { id: 'in_progress', label: 'In progress' },
  { id: 'done', label: 'Done' },
] as Column[]

/** `in_review` → `In review`. */
export const sentence = (id: string): string => {
  const words = id.replace(/[_-]+/g, ' ').trim()
  return words.charAt(0).toUpperCase() + words.slice(1)
}

/**
 * The places of the card of a ticket that is in `status`, as the iii app's own card has them
 * (desktop/src/chat/ticket_board.rs): To do, In progress, Done, and the one it is in when that is another, in the
 * board's order. Of a board with other columns, the first, the middle and the last.
 */
export function placesOf(columns: readonly Column[], status: string): Column[] {
  const board = columns.length ? columns : USUAL
  const usual = (c: Column) => USUAL.some((u) => u.id === c.id)
  const whole = board.filter(usual).length === USUAL.length
  const n = board.length
  const shown = board.filter(
    (c, i) => c.id === status || (whole ? usual(c) : n <= 3 || [0, Math.floor(n / 2), n - 1].includes(i)),
  )
  return status && !shown.some((c) => c.id === status)
    ? [...shown, { ...USUAL[0], id: status, label: sentence(status) }]
    : shown
}

/** Whose a ticket is, as the board says it: the person's own are "You". */
export const whose = (assignee: string | null): string | null =>
  assignee === null ? null : assignee === 'user' ? 'You' : sentence(assignee)

/** The label of a column, or of its id before the board said its own. */
export const placeName = (columns: readonly Column[], status: string): string => {
  const said = statusLabel(columns.length ? columns : USUAL, status)
  return said === status ? sentence(status) : said
}

/** Each ticket once, in the order they came, as the last call about it left it. */
export const latest = (told: readonly Told[]): Told[] => [...new Map(told.map((t) => [t.id, t])).values()]

/** The tickets in words: what is found, copied and read aloud. */
export function words(tickets: readonly Told[]): string {
  return latest(tickets)
    .map((t) => `${t.key} ${t.title}: ${placeName([], t.status)}`)
    .join('\n')
}
