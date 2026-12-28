/** The sentence of a ticket's state: `In Review with Backend Engineer, high priority, of Webhooks v2.` Pure: no `iii`. */

import type { SentencePart } from '@iii-dev/native-ui'
import type { Column, Ticket } from './api'
import { cut, statusLabel, whole } from './format'
import type { Names } from './look'

const MOST = 48

/**
 * Each slot (`status`, `who`, `priority`, `project`, `release`) opens its own
 * choice; a project or a release it doesn't have isn't said. All words while
 * the ticket can't change (`still`).
 */
export function stateSentence(t: Ticket, columns: readonly Column[], names: Names, still: boolean): SentencePart[] {
  const slot = (id: string, words: string, label: string): SentencePart => {
    const text = cut(words, MOST)
    if (still) return text
    return { id, text: text.length < 24 ? whole(text) : text, label }
  }
  const who = t.assignee === 'user' ? 'you' : t.assignee ? names.person(t.assignee, t.assignee_owner) : 'nobody yet'
  const priority = t.priority ? `${t.priority} priority` : 'no priority'
  const parts = [
    slot('status', statusLabel(columns, t.status), 'Column'),
    'with',
    slot('who', who, 'Who it is with'),
    ',',
    slot('priority', priority, 'Priority'),
  ]
  if (t.project_id) parts.push(', of', slot('project', names.project(t.project_id), 'Project'))
  if (t.release_id) parts.push(', in release', slot('release', names.release(t.release_id), 'Release'))
  parts.push('.')
  return parts
}
