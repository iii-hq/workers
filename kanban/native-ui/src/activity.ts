/**
 * The ticket's conversation as the screen lists it: the comments, threaded
 * (each root in its place, its replies right after it), and between them what
 * changed, folded to a line. Pure: no `iii`.
 */

import type { Activity, Ask, Change, Column, Comment, Ticket } from './api'
import { closedBy, endWords, lead, UNHEARD, wholeAnswer } from './asks'
import { dateOf, dayOf } from './days'
import { cut, last, listed, statusLabel } from './format'

/** One row of the conversation. `kind` picks the template: 0 changes, 1 a comment (or a reply). */
export interface TalkRow {
  key: string
  kind: 0 | 1
  /** A reply, drawn under its root and indented. */
  isReply: boolean
  /** The author or actor, by name. */
  who: string
  /** What the face is made of (rows.ts). */
  face: string
  icon: string
  hue: string
  /** A change's sentence, after its actor's name; a comment's body (Markdown). */
  text: string
  at: number | null
  hasAt: boolean
  /** A comment's id and the root it belongs to (replies answer the root). */
  comment: string
  root: string
  canReply: boolean
  /** Several changes in a row, on one line: a touch lists them. */
  run: string
  isRun: boolean
  runIcon: string
}

const text = (v: unknown): string | null => (typeof v === 'string' && v ? v : null)
const list = (v: unknown): string[] =>
  Array.isArray(v) ? [...new Set(v.filter((s): s is string => typeof s === 'string'))] : []

function labelSentence(change: Change): string {
  const from = list(change.from)
  const to = list(change.to)
  const parts = [
    { verb: 'added', labels: to.filter((l) => !from.includes(l)) },
    { verb: 'removed', labels: from.filter((l) => !to.includes(l)) },
  ].filter((p) => p.labels.length > 0)
  if (!parts.length) return 'changed the labels'
  return parts
    .map((p) => `${p.verb} the ${p.labels.length === 1 ? 'label' : 'labels'} ${p.labels.join(', ')}`)
    .join(', ')
}

function parentSentence(change: Change): string {
  const [from, to] = [text(change.from), text(change.to)]
  if (from && to) return `made this a subtask of ${to} instead of ${from}`
  if (to) return `made this a subtask of ${to}`
  if (from) return `detached this from ${from}`
  return 'changed the parent'
}

function planSentence(change: Change): string {
  const [from, to] = [text(change.from), text(change.to)]
  if (from && to) return `moved this from ${from} to ${to}`
  if (to) return `added this to ${to}`
  if (from) return `removed this from ${from}`
  return `changed the ${change.field}`
}

/** What it comes after: the whole list before, and after. */
function afterSentence(change: Change): string {
  const [from, to] = [list(change.from), list(change.to)]
  const put = to.filter((k) => !from.includes(k))
  const off = from.filter((k) => !to.includes(k))
  return (
    [put.length ? `put this after ${listed(put)}` : '', off.length ? `took away “After ${listed(off)}”` : '']
      .filter(Boolean)
      .join(', ') || 'changed what this comes after'
  )
}

const FIELDS: Record<string, string> = {
  title: 'the title',
  description: 'the description',
  priority: 'the priority',
  labels: 'the labels',
  pills: 'the pills',
  criteria: 'what done means',
}

/** One thing done means: met, not any more, or not asked any more. */
const pointSentence = ({ from, to }: Change) => {
  const point = text(to) ?? text(from)
  return point ? `${text(to) ? 'met' : 'took back'} “${cut(point, 80)}”` : 'changed what done means'
}

/** The worker says after the words whether it was met. */
const droppedSentence = (from: string) => {
  const [, point, was] = /^(.*?)(?: \(it was (met|not met)\))?$/s.exec(from) ?? []
  return `dropped “${cut(point ?? from, 80)}”${was ? `, which was ${was}` : ''}`
}

function changeSentence(change: Change, columns: readonly Column[], nameOf: (id: string) => string): string {
  switch (change.field) {
    case 'status':
      return `moved this from ${statusLabel(columns, String(change.from))} to ${statusLabel(columns, String(change.to))}`
    case 'assignee':
      return change.to ? `assigned this to ${nameOf(String(change.to))}` : 'unassigned this'
    case 'labels':
      return labelSentence(change)
    case 'parent':
      return parentSentence(change)
    case 'after':
      return afterSentence(change)
    case 'project':
    case 'release':
    case 'milestone':
      return planSentence(change)
    case 'claim':
      return change.to ? 'started working on this' : 'stopped working on this'
    // Between one's own board and the team's.
    case 'board':
      return `moved this from ${text(change.from)} to ${text(change.to)}`
    case 'criterion':
      return pointSentence(change)
    case 'criterion_dropped':
      return droppedSentence(text(change.from) ?? '')
    case 'due_at': {
      const day = dayOf(text(change.to))
      return day === null ? 'took the due date off' : `made it due ${dateOf(day, day)}`
    }
    default:
      return `changed ${FIELDS[change.field] ?? change.field}`
  }
}

function subtaskSentence(entry: Activity): string {
  const change = entry.changes.find((c) => c.field === 'subtask')
  const key = text(change?.to) ?? text(change?.from)
  const verb = entry.type === 'subtask.removed' ? 'removed' : 'added'
  return key ? `${verb} subtask ${key}` : `${verb} a subtask`
}

/** What an entry says, after its actor's name. */
export function sentence(entry: Activity, columns: readonly Column[], nameOf: (id: string) => string): string {
  switch (entry.type) {
    case 'ticket.created':
      return `created this in ${statusLabel(columns, String(entry.changes[0]?.to ?? ''))}`
    case 'ticket.moved':
      return entry.changes[0] ? changeSentence(entry.changes[0], columns, nameOf) : 'moved this'
    case 'ticket.updated':
      return entry.changes.length
        ? entry.changes.map((c) => changeSentence(c, columns, nameOf)).join(', ')
        : 'updated this'
    case 'subtask.added':
    case 'subtask.removed':
      return subtaskSentence(entry)
    case 'ticket.deleted':
      return 'deleted this ticket'
    case 'ticket.restored':
      return 'restored this ticket'
    default:
      return entry.type
  }
}

/** The glyph of an event: what happened, not that something did. */
export function eventIcon(entry: Activity): string {
  switch (entry.type) {
    case 'ticket.created':
      return 'circle-plus'
    case 'ticket.moved':
      return 'arrow-right'
    case 'ticket.deleted':
      return 'trash'
    case 'ticket.restored':
      return 'rotate-ccw'
    case 'subtask.added':
    case 'subtask.removed':
      return 'list-tree'
    default: {
      const only = (...fields: string[]) =>
        entry.changes.length > 0 && entry.changes.every((c) => fields.includes(c.field))
      return only('labels')
        ? 'tag'
        : only('parent')
          ? 'list-tree'
          : only('project', 'release', 'milestone')
            ? 'flag'
            : only('criterion')
              ? 'circle-check'
              : only('after')
                ? 'corner-down-right'
                : 'pencil'
    }
  }
}

const addedKey = (entry: Activity): string | null =>
  entry.type === 'subtask.added' ? text(entry.changes.find((c) => c.field === 'subtask')?.to) : null

export interface Who {
  /** `owner`: whose agent it is, on a team's board. */
  name(id: string, owner?: string | null): string
  /** The colour of their face. */
  hue(id: string): string
  /** Who asked a question: `id` may be a session nobody named. */
  asker(id: string, owner?: string | null): string
  /** Somebody of the team, not an agent. */
  person(id: string): boolean
}

const time = (iso: string) => {
  const at = Date.parse(iso)
  return Number.isNaN(at) ? null : at
}

const BLANK: Omit<TalkRow, 'key'> = {
  kind: 0,
  isReply: false,
  who: '',
  face: '',
  icon: '',
  hue: 'none',
  text: '',
  at: null,
  hasAt: false,
  comment: '',
  root: '',
  canReply: false,
  run: '',
  isRun: false,
  runIcon: 'chevron-down',
}

/** What an agent asked, without the marks the worker puts in the comment for other readers. */
const questionText = (ask: Ask) =>
  ask.items
    .map((item) => {
      const { ask: words, more } = lead(item.question)
      return more ? `**${words}**\n\n${more}` : `**${words}**`
    })
    .concat(ask.why || [])
    .join('\n\n')

function commentText(c: Comment, comments: readonly Comment[], who: Who): string {
  if (c.question) return questionText(c.question)
  if (!c.answer) return c.body
  const question = closedBy(comments, c)
  const said = wholeAnswer(c.answer.text, question?.question?.items ?? [])
  if (question?.recorded_by) return `Chose without asking: ${said}`
  if (c.answer.outcome === 'not_delivered') return [said, `*${UNHEARD}.*`].filter(Boolean).join('\n\n')
  return c.answer.outcome === 'answered' ? said : endWords(c.answer, who.name(c.author, c.owner))
}

/**
 * The rows, oldest first: the changes (several subtasks added in a row by one
 * actor are one; changes with no comment between them are one line until it
 * is `unfolded`), and the comments threaded, a reply right after its root (a
 * reply whose root is gone stands on its own).
 */
export function conversation(
  ticket: Ticket,
  columns: readonly Column[],
  who: Who,
  canReply: boolean,
  unfolded: ReadonlySet<string>,
): TalkRow[] {
  const comments = new Map(ticket.comments.map((c) => [c.id, c]))
  /**
   * The root a comment answers: up its parents while they exist. The worker
   * keeps replies one level deep, but stored data may not: a reply to a reply
   * goes under the first one's root, and a comment in a parent cycle (or its
   * own parent) is a root of its own.
   */
  const rootOf = (c: Comment): Comment => {
    const seen = new Set<string>()
    let at = c
    while (at.parent_id && !seen.has(at.id)) {
      const parent = comments.get(at.parent_id)
      if (!parent) break
      seen.add(at.id)
      at = parent
    }
    return seen.has(at.id) ? c : at
  }
  const roots = new Map(ticket.comments.map((c) => [c.id, rootOf(c).id]))
  const replies = new Map<string, Comment[]>()
  for (const c of ticket.comments) {
    const root = roots.get(c.id) as string
    if (root === c.id) continue
    const thread = replies.get(root) ?? []
    thread.push(c)
    replies.set(root, thread)
  }
  const isRoot = (c: Comment) => roots.get(c.id) === c.id
  const rows: TalkRow[] = []
  const placed = new Set<string>()
  const commentRow = (c: Comment, reply: boolean): TalkRow => {
    const at = time(c.created_at)
    const question = c.question ? c : closedBy(ticket.comments, c)
    // The one who asked speaks too where nobody answered: it took the question back, or went on by itself.
    const alone =
      !!question?.recorded_by || c.answer?.outcome === 'withdrawn' || c.answer?.outcome === 'expired_default'
    const speaker = question && (c.question || alone) ? question : c
    const name = speaker === question ? who.asker(question.author, question.owner) : who.name(c.author, c.owner)
    const you = name === 'You'
    return {
      ...BLANK,
      key: `c:${c.id}`,
      kind: 1,
      isReply: reply,
      who: name,
      face: you ? '' : name,
      icon: you || who.person(speaker.author) ? 'user-round' : 'bot',
      hue: you ? 'none' : who.hue(speaker.author),
      text: commentText(c, ticket.comments, who),
      at,
      hasAt: at !== null,
      comment: c.id,
      root: roots.get(c.id) ?? c.id,
      canReply,
    }
  }

  /** The changes since the last comment: `text`, after the actor's name. */
  let run: { entry: Activity; text: string; icon: string; added: string[] }[] = []
  const flush = () => {
    if (!run.length) return
    const line = ({ entry, text: words, icon }: (typeof run)[number]): TalkRow => {
      const at = time(entry.at)
      return {
        ...BLANK,
        key: `a:${entry.id}`,
        who: who.name(entry.actor, entry.owner),
        text: `${who.name(entry.actor, entry.owner)} ${words}`,
        icon,
        at,
        hasAt: at !== null,
      }
    }
    // Named by its first change: the line stays the same one while more come.
    const id = run[0].entry.id
    const open = unfolded.has(id)
    if (run.length > 1) {
      const newest = line(last(run) as (typeof run)[number])
      rows.push({
        ...newest,
        key: `r:${id}`,
        text: open ? `${run.length} changes` : `${run.length} changes. ${newest.text}`,
        icon: 'history',
        run: id,
        isRun: true,
        runIcon: open ? 'chevron-up' : 'chevron-down',
      })
    }
    if (run.length === 1 || open) rows.push(...run.map(line))
    run = []
  }
  /** A root and its replies after it; a reply on its own when its root is not listed. */
  const pushComment = (c: Comment) => {
    if (placed.has(c.id)) return
    flush()
    placed.add(c.id)
    const root = isRoot(c)
    rows.push(commentRow(c, !root))
    if (root) for (const r of replies.get(c.id) ?? []) pushComment(r)
  }

  for (const entry of [...ticket.activity].sort((a, b) => a.seq - b.seq)) {
    if (entry.type === 'comment.created') {
      const c = entry.comment_id ? comments.get(entry.comment_id) : undefined
      // A reply is placed with its root, in the root's place.
      if (c) pushComment(isRoot(c) ? c : (comments.get(roots.get(c.id) as string) ?? c))
      continue
    }
    const key = addedKey(entry)
    const before = last(run)
    const same = before?.entry.actor === entry.actor && before.entry.owner === entry.owner
    if (key && before?.added.length && same) {
      before.added.push(key)
      before.text = `added ${before.added.length} subtasks, ${before.added[0]} to ${key}`
      continue
    }
    run.push({
      entry,
      text: key ? `added subtask ${key}` : sentence(entry, columns, who.name),
      icon: eventIcon(entry),
      added: key ? [key] : [],
    })
  }
  flush()
  // Comments the activity does not list (an older worker, a bounded read): at the end, oldest first, roots with
  // their replies; every comment is listed once. The same instant keeps the worker's order (a stable sort).
  const sorted = [...ticket.comments].sort((a, b) =>
    a.created_at < b.created_at ? -1 : a.created_at > b.created_at ? 1 : 0,
  )
  for (const c of sorted) if (isRoot(c)) pushComment(c)
  for (const c of sorted) pushComment(c)
  return rows
}
