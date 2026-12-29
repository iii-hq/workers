/**
 * A comment that was sent and never answered for: it may be on the ticket, or land on it later. Writing it again without
 * looking would say it twice.
 */

import { type Comment, type Ticket, workerNow } from './api'

export interface Doubt {
  body: string
  parent: string | null
  /** The comments there were, and when the ticket had changed last, by the worker's clock. */
  before: ReadonlySet<string>
  since: number
  /** When it was sent, by this device's and by the worker's. */
  at: number
  there: number
}

/** A comment that went out arrives in this time or not at all: the same words later are somebody's own. */
const ARRIVES_WITHIN = 10 * 60_000

/** What to look for when nobody says whether `body` arrived; `t` is the ticket before it goes. */
export const doubtOf = (t: Ticket, body: string, parent: string | null): Doubt => ({
  body,
  parent,
  before: new Set(t.comments.map((c) => c.id)),
  since: Date.parse(t.updated_at),
  at: Date.now(),
  there: workerNow(),
})

/**
 * Whether `t` has the comment nobody knew about. The same words by somebody else in the minutes after it would pass
 * for it. Read here in that time, or written in it: each by one clock, as they may not agree.
 */
export function arrived(t: Ticket, d: Doubt): boolean {
  const inTime = Date.now() - d.at <= ARRIVES_WITHIN
  return t.comments.some(
    (c: Comment) =>
      c.author === 'user' &&
      c.body === d.body &&
      c.parent_id === d.parent &&
      !d.before.has(c.id) &&
      !(Date.parse(c.created_at) < d.since) &&
      (inTime || Date.parse(c.created_at) - d.there <= ARRIVES_WITHIN),
  )
}
