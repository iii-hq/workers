/**
 * An open ticket kept up with the events it hears, without reading it again:
 * each event carries the card, the activity it recorded and the comment it
 * brought. Activities are numbered from 1 in each ticket, so a gap says that
 * something was missed: only then is the ticket read again. Pure: no `iii`.
 */

import type { Activity, Brief, ChangeEvent, Summary, Ticket } from './api'
import { openIn } from './api'
import type { Stage } from './stages'
import { heardOf, tieOf, withAfter } from './ties'

/** What `follow` needs to know of the board. */
export interface Around {
  done: string
  canceled: string | null
  stages: ReadonlyMap<string, Stage>
  /** A card the app holds, for a parent's name. */
  card(id: string): Summary | undefined
}

export type Followed = { ticket: Ticket; missing: boolean }

export const briefOf = (s: Summary): Brief => ({
  id: s.id,
  key: s.key,
  title: s.title,
  status: s.status,
  deleted_at: s.deleted_at,
  project_id: s.project_id,
  release_id: s.release_id,
})

const numberOf = (key: string) => Number(key.slice(key.lastIndexOf('-') + 1)) || 0
const byNumber = (a: { key: string }, b: { key: string }) => numberOf(a.key) - numberOf(b.key)

function progressOf(children: readonly Brief[], around: Around): Ticket['progress'] {
  const live = children.filter((c) => !c.deleted_at && c.status !== around.canceled)
  return { done: live.filter((c) => c.status === around.done).length, total: live.length }
}

/**
 * The ticket after `event`, and whether something in between is missing. Another ticket's event may touch it too,
 * unless it is `late` (state.ts `onChange`): its card is older than the one this ticket already followed.
 */
export function follow(t: Ticket, event: ChangeEvent, around: Around, late = false): Followed {
  const s = event.ticket
  if (!s) return { ticket: t, missing: false }
  if (s.id === t.id) return itself(t, s, event, around)
  return late ? { ticket: t, missing: false } : ties(family(t, s, around), s, event, around)
}

/**
 * What it comes after, and what waits for it, once `s` changed. Before the columns are read only the worker knows what
 * the one `s` is in stands for: the ticket is read again.
 */
function ties(before: Ticket, s: Summary, { activity: a }: ChangeEvent, { stages }: Around): Followed {
  const t = heardOf(before, s, stages)
  const unknown = !stages.has(s.status) && !s.deleted_at
  const same = { ticket: t, missing: unknown && t.after_ids.includes(s.id) }
  if (!t.waited_by) return same
  const here = t.waited_by.some((w) => w.id === s.id)
  const named = s.after_ids.includes(t.id)
  // Of the ones the worker left out only the number is known: it says it again when one may have come or gone.
  if (!here && t.waited_more)
    return a?.changes.some((c) => c.field === 'after') || (named && COMES_OR_GOES.has(a?.type ?? ''))
      ? { ticket: t, missing: true }
      : same
  const waits = named && !s.deleted_at
  if (!here && !waits) return same
  const others = t.waited_by.filter((w) => w.id !== s.id)
  const said = t.waited_by.find((w) => w.id === s.id)
  const waited_by = waits ? [...others, tieOf(s, stages, said)].sort(byNumber) : others
  // One less of the ones it listed: the next one takes its place.
  return { ticket: { ...t, waited_by }, missing: waits ? unknown : t.waited_more > 0 }
}
const COMES_OR_GOES = new Set(['ticket.created', 'ticket.deleted', 'ticket.restored'])

function family(t: Ticket, s: Summary, around: Around): Ticket {
  if (t.parent?.id === s.id) return { ...t, parent: briefOf(s) }
  const at = t.children.findIndex((c) => c.id === s.id)
  const belongs = s.parent_id === t.id && !s.deleted_at
  if (at < 0 && !belongs) return t
  const others = t.children.filter((c) => c.id !== s.id)
  const children = belongs ? [...others, briefOf(s)].sort(byNumber) : others
  return { ...t, children, progress: progressOf(children, around) }
}

function itself(t: Ticket, s: Summary, event: ChangeEvent, around: Around): Followed {
  // Heard after the read that already held it.
  if (Date.parse(s.updated_at) < Date.parse(t.updated_at)) return { ticket: t, missing: false }
  const { activity: a, comment } = event
  // A card doesn't say what became of the ones it comes after, only whether they are over; and one of them may have
  // been heard of before this.
  let missing = false
  const own = withAfter(s, (id, said) => {
    const card = around.card(id)
    if (card) return tieOf(card, around.stages)
    const was = t.after.find((a) => a.id === id)
    // Set just now, or deleted since this was written: nothing here says which.
    if (said && !was) missing = true
    return said && was?.done === said.done ? { ...said, stage: said.stage ?? was.stage } : said
  })
  const next: Ticket = { ...t, ...own }
  // One is over, and it isn't known how.
  if (own.after.some((x) => x.done && !x.stage)) missing = true
  // An activity the ticket already has: a card put higher in its column, or a write this screen made.
  if (a && a.seq <= t.activity_total) return { ticket: next, missing }
  if (!a || a.seq !== t.activity_total + 1) return { ticket: next, missing: true }
  next.activity = [...t.activity, a]
  next.activity_total = a.seq
  if (a.type === 'comment.created') {
    if (comment) next.comments = [...t.comments.filter((c) => c.id !== comment.id), comment]
    else missing = true
    next.open_questions = openIn(next.comments).length
  }
  for (const change of a.changes) if (!apply(next, change, around)) missing = true
  return { ticket: next, missing }
}

/** What a change says beyond the card's own fields; false when the event doesn't say enough. */
function apply(t: Ticket, { field, to }: Activity['changes'][number], around: Around): boolean {
  // The card has only how many are met.
  if (field.startsWith('criteri')) return false
  if (field === 'description') {
    if (typeof to !== 'string') return false
    t.description = to
  } else if (field === 'claim' || (t.claim && (field === 'status' || field === 'assignee'))) {
    // Who took it since when, and whether that is over, is only on the ticket.
    return false
  } else if (field === 'parent') {
    const parent = t.parent_id ? around.card(t.parent_id) : undefined
    t.parent = parent ? briefOf(parent) : null
    return !t.parent_id || !!parent
  }
  return true
}
