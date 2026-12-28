/**
 * An open ticket kept up with the events it hears, without reading it again:
 * each event carries the card, the activity it recorded and the comment it
 * brought. Activities are numbered from 1 in each ticket, so a gap says that
 * something was missed: only then is the ticket read again. Pure: no `iii`.
 */

import type { Activity, Brief, ChangeEvent, Summary, Ticket } from './api'
import { openIn } from './api'

/** What `follow` needs to know of the board. */
export interface Around {
  done: string
  canceled: string | null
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
  return { ticket: late ? t : family(t, s, around), missing: false }
}

function family(t: Ticket, s: Summary, around: Around): Ticket {
  if (t.parent?.id === s.id) return { ...t, parent: briefOf(s) }
  const at = t.children.findIndex((c) => c.id === s.id)
  const belongs = s.parent_id === t.id && !s.deleted_at
  if (at < 0 && !belongs) return t
  const others = t.children.filter((c) => c.id !== s.id)
  const children = belongs ? [...others, briefOf(s)].sort((a, b) => numberOf(a.key) - numberOf(b.key)) : others
  return { ...t, children, progress: progressOf(children, around) }
}

function itself(t: Ticket, s: Summary, event: ChangeEvent, around: Around): Followed {
  // Heard after the read that already held it.
  if (Date.parse(s.updated_at) < Date.parse(t.updated_at)) return { ticket: t, missing: false }
  const { activity: a, comment } = event
  const next: Ticket = { ...t, ...s }
  // An activity the ticket already has: a card put higher in its column, or a write this screen made.
  if (a && a.seq <= t.activity_total) return { ticket: next, missing: false }
  if (!a || a.seq !== t.activity_total + 1) return { ticket: next, missing: true }
  next.activity = [...t.activity, a]
  next.activity_total = a.seq
  let missing = false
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
