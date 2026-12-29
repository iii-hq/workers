/** What the pure tests make boards and tickets of. */
import type { Activity, Change, Comment, Summary, Ticket } from '../src/api'

export const at = (s: number) => new Date(Date.UTC(2026, 9, 1, 0, 0, s)).toISOString()

export function card(id: string, status: string, order: number, fields: Partial<Summary> = {}): Summary {
  return {
    id,
    key: `KAN-${id.slice(1)}`,
    title: id,
    status,
    priority: 'medium',
    assignee: null,
    labels: [],
    pills: [],
    order,
    created_at: at(0),
    updated_at: at(order),
    deleted_at: null,
    comment_count: 0,
    open_questions: 0,
    parent_id: null,
    project_id: null,
    release_id: null,
    milestone_ids: [],
    due_at: null,
    met: { met: 0, total: 0 },
    plan: null,
    after: [],
    after_ids: (fields.after ?? []).map((t) => t.id),
    ...fields,
  }
}

export const COLUMNS = [
  { id: 'backlog', label: 'Backlog' },
  { id: 'todo', label: 'To do' },
  { id: 'in_progress', label: 'In progress' },
  { id: 'in_review', label: 'In review' },
  { id: 'done', label: 'Done' },
  { id: 'canceled', label: 'Canceled' },
]
export const BOARD = { columns: COLUMNS, done: 'done', canceled: 'canceled' }

export const comment = (id: string, fields: Partial<Comment> = {}): Comment => ({
  id,
  parent_id: null,
  body: id,
  author: 'tech-lead',
  created_at: at(2),
  question: null,
  answer: null,
  recorded_by: null,
  ...fields,
})

export const entry = (seq: number, type: string, changes: Change[] = [], fields: Partial<Activity> = {}): Activity => ({
  id: `e${seq}`,
  seq,
  type,
  actor: 'tech-lead',
  at: at(seq),
  changes,
  comment_id: null,
  ...fields,
})

/** A comment and the activity that says it came. */
export const said = (seq: number, c: Comment) =>
  entry(seq, 'comment.created', [], { comment_id: c.id, actor: c.author, at: c.created_at })

export function ticket(fields: Partial<Ticket> = {}): Ticket {
  const activity = fields.activity ?? []
  return {
    ...card('t1', 'todo', 1),
    description: '',
    created_by: 'user',
    parent: null,
    children: [],
    progress: { done: 0, total: 0 },
    criteria: [],
    steps: [],
    waited_by: [],
    waited_more: 0,
    comments: [],
    activity,
    activity_total: activity.length ? activity[activity.length - 1].seq : 0,
    ...fields,
  }
}
