/** The sentence of a ticket's state: `In Review with Backend Engineer, high priority, of Webhooks v2.` Pure: no `iii`. */

import type { SentencePart } from '@iii-dev/native-ui'
import type { Column, Ticket } from './api'
import { type Day, dayOf, nearOf } from './days'
import { cut, statusLabel, whole } from './format'
import { type Names, some } from './look'

const MOST = 48

/**
 * Each slot (`status`, `who`, `milestones`, `priority`, `due`, `project`,
 * `release`) opens its own choice; what it doesn't have isn't said. All words while
 * the ticket can't change (`still`).
 */
export function stateSentence(
  t: Ticket,
  columns: readonly Column[],
  names: Names,
  still: boolean,
  today: Day,
): SentencePart[] {
  const slot = (id: string, words: string, label: string, most = MOST): SentencePart => {
    const text = cut(words, most)
    if (still) return text
    return { id, text: text.length < 24 ? whole(text) : text, label }
  }
  const who = t.assignee === 'user' ? 'you' : t.assignee ? names.person(t.assignee, t.assignee_owner) : 'nobody yet'
  const priority = t.priority ? `${t.priority} priority` : 'no priority'
  const parts = [slot('status', statusLabel(columns, t.status), 'Column'), 'with', slot('who', who, 'Who it is with')]
  if (t.milestone_ids.length)
    parts.push(', for', slot('milestones', some(t.milestone_ids.map(names.milestone), ''), 'Milestones', 100))
  parts.push(',', slot('priority', priority, 'Priority'))
  const due = dayOf(t.due_at)
  if (due !== null) parts.push(', due', slot('due', nearOf(due, today), 'The day it is due'))
  if (t.project_id) parts.push(', of', slot('project', names.project(t.project_id), 'Project'))
  if (t.release_id) parts.push(', in release', slot('release', names.release(t.release_id), 'Release'))
  parts.push('.')
  return parts
}
