/**
 * Typed wrappers over the kanban worker's functions and the `kanban::on-change`
 * event function it observes, as the native app uses them (the wire source is
 * kanban/src/functions.rs, questions.rs and events.rs). Every answer is read entry by
 * entry: a bad entry is skipped, a field of the wrong type takes its default.
 */

import { IiiError, iii, type JsonObject, type Unsubscribe } from '@iii-dev/native-ui'
import { movedAt } from './board'
import { soughtIn } from './filters'
import { type Milestone, milestoneOf, type Overview, overviewOf, type PlanCount, planOf } from './overview'
import { arr, countOf, each, num, obj, objs, type Raw, str, strings, strOrNull } from './read'
import { type Tie, tiesOf } from './ties'

export interface Column {
  id: string
  label: string
  /** `todo`, `doing`, `review`, `done` or `canceled`, when the configuration says so (stages.ts works it out otherwise). */
  stage?: string | null
}

export interface Pill {
  icon: string
  text: string
}

/** A board card (`TicketSummary`, kanban/src/board.rs). */
export interface Summary {
  id: string
  key: string
  title: string
  status: string
  priority: string
  assignee: string | null
  /** On a team's board, whose agent the assignee is; `user` for one's own. */
  assignee_owner?: string | null
  labels: string[]
  pills: Pill[]
  order: number
  created_at: string
  updated_at: string
  deleted_at: string | null
  comment_count: number
  parent_id: string | null
  project_id: string | null
  release_id: string | null
  /** Questions on it that nobody answered yet. */
  open_questions: number
  milestone_ids: string[]
  /** `YYYY-MM-DD`. */
  due_at: string | null
  /** How many of the things done means are met. */
  met: { met: number; total: number }
  plan: PlanCount | null
  /** The tickets it comes after, in the order they were set, without the deleted ones; `after_ids` has those too. */
  after: Tie[]
  after_ids: string[]
  /** The board it is on (absent = this machine's). */
  board?: Which
}

/** This machine's board, or its team's. */
export type Which = 'local' | 'team'

/** Who is working on a ticket now (`kanban::ticket::claim`). */
export interface Claim {
  by: string
  owner: string | null
  at: string
}

/** One thing done means, and how it is known to be so. */
export interface Criterion {
  id: string
  text: string
  met: boolean
  proof: { text: string; link: string | null } | null
  by: string | null
}

export interface PlanStep {
  id: string
  title: string
  state: 'todo' | 'doing' | 'done'
  /** When it came to that state. */
  at: string | null
}

/** A ticket in short: a parent, a child (`Brief`). */
export interface Brief {
  id: string
  key: string
  title: string
  status: string
  deleted_at: string | null
  project_id: string | null
  release_id: string | null
}

export interface AskOption {
  label: string
  description: string
  /** What the agent would choose. */
  recommended: boolean
}

export interface AskItem {
  header: string
  question: string
  multi: boolean
  options: AskOption[]
  /** An answer in the person's own words is taken too. */
  free: boolean
}

/** What an agent asks (`Question`, kanban/src/store.rs): one ask may hold several questions. */
export interface Ask {
  session_id: string
  items: AskItem[]
  why: string
  /** Epoch ms. */
  asked_at: number
}

/** `unknown`: a word of a newer worker's. The question is over, and nothing says that somebody answered it. */
export type Outcome = 'answered' | 'dismissed' | 'withdrawn' | 'expired_default' | 'not_delivered' | 'unknown'

export interface Comment {
  id: string
  parent_id: string | null
  body: string
  author: string
  /** Whose agent `author` is, on a team's board. */
  owner?: string | null
  created_at: string
  /** Set on a question an agent asked. */
  question: Ask | null
  /** Set on the reply that closed a question. */
  answer: { text: string; outcome: Outcome } | null
  /** The agent that wrote down a choice it made without asking: closed from the start. */
  recorded_by: string | null
}

/** An open question: the comment that asks it and its ticket. */
export interface OpenAsk extends Ask {
  /** The question comment's id. */
  id: string
  ticket_id: string
  author: string
  /** On a team's board, whose agent asks: only their machine can hand it the answer. */
  owner?: string | null
}

/** One question's answer, as `kanban::question::answer` takes it. */
export interface AskAnswer {
  header: string
  choice?: string
  choices?: string[]
  other?: string
  skipped?: boolean
}

export interface Change {
  field: string
  from: unknown
  to: unknown
}

export interface Activity {
  id: string
  seq: number
  type: string
  actor: string
  owner?: string | null
  at: string
  changes: Change[]
  comment_id: string | null
}

export interface Ticket extends Summary {
  description: string
  created_by: string
  claim?: Claim | null
  comments: Comment[]
  activity: Activity[]
  parent: Brief | null
  children: Brief[]
  progress: { done: number; total: number }
  criteria: Criterion[]
  steps: PlanStep[]
  /** The tickets that come after it; null from a worker that has no such thing. */
  waited_by: Tie[] | null
  /** How many more of them there are than `waited_by` has. */
  waited_more: number
  /** Activity entries the worker has; `activity` holds fewer when old changes were left out. */
  activity_total: number
}

/** Who a ticket can go to: an agent profile and, on a team's board, a person. */
export interface Agent {
  id: string
  name: string
  color: string | null
  person?: boolean
  /** Left the team: old tickets still show the name, and nothing new goes to them. */
  gone?: boolean
}

/** The team's board of this machine, on another engine. */
export interface Remote {
  host: string
  /** One's name there, once it said so. */
  user: string | null
  connected: boolean
  /** Why it is not connected, once that is known, and what kind of reason. */
  error: string | null
  code: string | null
}

export interface Person {
  /** What a ticket's `assignee` is for them: `user` for oneself. */
  id: string
  /** What the worker calls them; `label` is for people to read. */
  name: string
  label: string
  you: boolean
  host: boolean
  admin: boolean
  connected: boolean
  active: boolean
}

/** Who works on a board (`kanban::member::list`). `team` false: only oneself. */
export interface People {
  team: boolean
  admin: boolean
  /** Where the team knows accounts: the link for whoever has one, with no secret in it. */
  link: string | null
  people: Person[]
  /** `anyone`: a link that lets in whoever has it, `used` times so far; its name is empty. */
  invites: { id: string; name: string; anyone: boolean; used: number; expires_at: string }[]
}

export type NoticeKind = 'assigned' | 'question' | 'mention' | 'reply' | 'comment'

/** Something that asks for one's attention, on either board. */
export interface Notice {
  id: string
  kind: NoticeKind
  key: string
  title: string
  text: string
  by: string
  owner: string | null
  at: string
  read: boolean
  board: Which
}

export interface Inbox {
  notices: Notice[]
  unread: number
  /** Why the team's are missing. */
  team_error: string | null
}

export interface Project {
  id: string
  name: string
  color: string | null
  lead: string | null
  /** One run of an agent kit, not somebody's project. */
  run: boolean
  archived: boolean
  total: number
  done: number
}

export interface Release {
  id: string
  name: string
  target_at: string | null
  released: boolean
  status: string
  total: number
  done: number
}

/** One column of a board read: its first rows and how many it has. */
export interface LaneRead extends Column {
  rows: Summary[]
  total: number
}

export interface BoardRead {
  columns: LaneRead[]
  ticket_count: number
  priorities: string[]
  default_status: string
  done_status: string
  canceled_status: string | null
  id_prefix: string
  /** The newest write this read holds: one stamped later is not in it (`as_of`; an older worker's read time). */
  as_of: string
  projects: Project[]
  releases: Release[]
  /** Of every project, each in its order; without their tickets. */
  milestones: Milestone[]
}

export interface Config {
  columns: Column[]
  priorities: string[]
  default_status: string
  done_status: string
  canceled_status: string | null
  id_prefix: string
}

export interface Links {
  mentions: Summary[]
  mentioned_by: Summary[]
}

/** A `kanban::on-change` delivery (args `ticket: summary`): a card, or an event that names no ticket. */
export interface ChangeEvent {
  event: string
  /** The board it happened on (absent = this machine's). */
  board?: Which
  at: string
  ticket: Summary | null
  /** The status this write moved the ticket from, when its activity says so. */
  from: string | null
  /** The comment a `comment.created` brought. */
  comment: Comment | null
  /** The ticket's last activity: this write's own, or an older one when the write recorded none (a card put higher). */
  activity: Activity | null
}

export const CHANGE_FN = 'kanban::on-change'
export const CONFIG_EVENT = 'config.updated'
/** Called for each change that asks for one's attention. */
export const NOTICE_FN = 'kanban::on-notice'
/** A project, a release or a milestone changed. */
export const PLAN_EVENT = 'plan.updated'
/** Somebody began or stopped working on a ticket. */
export const WORKING_EVENT = 'working.updated'
const WITHOUT_TICKET: readonly string[] = [CONFIG_EVENT, PLAN_EVENT, WORKING_EVENT]

/**
 * What this app follows. Named one by one: the worker tells of plans, projects
 * and who works only to an observer that asks for them, and one that names
 * some gets no other. Another event of the worker's is added here to be heard.
 */
const EVENTS: readonly string[] = [
  ...['ticket.created', 'ticket.updated', 'ticket.moved', 'ticket.deleted', 'ticket.restored', 'ticket.progress'],
  ...['comment.created', ...WITHOUT_TICKET],
]

// ── Reading values ──────────────────────────────────────────────────────────

export function summaryOf(raw: Raw): Summary | null {
  const id = raw.id
  const key = raw.key
  if (typeof id !== 'string' || !id || typeof key !== 'string' || !key || typeof raw.status !== 'string') return null
  const after = tiesOf(raw.after)
  return {
    id,
    key,
    title: str(raw.title),
    status: raw.status,
    priority: str(raw.priority),
    assignee: strOrNull(raw.assignee),
    assignee_owner: strOrNull(raw.assignee_owner),
    labels: strings(raw.labels),
    pills: arr(raw.pills)
      .map(obj)
      .filter((p): p is Raw => !!p && typeof p.text === 'string' && !!p.text)
      .map((p) => ({ icon: str(p.icon), text: p.text as string })),
    order: num(raw.order),
    created_at: str(raw.created_at),
    updated_at: str(raw.updated_at),
    deleted_at: strOrNull(raw.deleted_at),
    comment_count: num(raw.comment_count ?? arr(raw.comments).length),
    parent_id: strOrNull(raw.parent_id),
    project_id: strOrNull(raw.project_id),
    release_id: strOrNull(raw.release_id),
    open_questions: num(raw.open_questions),
    milestone_ids: strings(raw.milestone_ids),
    due_at: strOrNull(raw.due_at),
    // A whole ticket has the things themselves, a card how many.
    met: Array.isArray(raw.criteria)
      ? { met: raw.criteria.filter((c) => obj(c)?.met === true).length, total: raw.criteria.length }
      : { met: countOf(obj(raw.criteria)?.met), total: countOf(obj(raw.criteria)?.total) },
    plan: planOf(raw.plan),
    ...(raw.board === 'team' ? { board: 'team' as const } : {}),
    after,
    after_ids: Array.isArray(raw.after_ids) ? strings(raw.after_ids) : after.map((t) => t.id),
  }
}

function criterionOf(raw: Raw): Criterion | null {
  const proof = obj(raw.proof)
  return typeof raw.id === 'string' && raw.id && str(raw.text).trim()
    ? {
        id: raw.id,
        text: str(raw.text),
        met: raw.met === true,
        proof: proof && str(proof.text) ? { text: str(proof.text), link: strOrNull(proof.link) } : null,
        by: strOrNull(raw.by),
      }
    : null
}

const stepOf = (raw: Raw): PlanStep | null =>
  typeof raw.id === 'string' && raw.id
    ? {
        id: raw.id,
        title: str(raw.title) || raw.id,
        state: raw.state === 'done' || raw.state === 'doing' ? raw.state : 'todo',
        at: strOrNull(raw.at),
      }
    : null

export const summariesOf = (v: unknown): Summary[] => each(v, summaryOf)

function briefOf(raw: Raw): Brief | null {
  if (typeof raw.id !== 'string' || !raw.id || typeof raw.key !== 'string') return null
  return {
    id: raw.id,
    key: raw.key,
    title: str(raw.title),
    status: str(raw.status),
    deleted_at: strOrNull(raw.deleted_at),
    project_id: strOrNull(raw.project_id),
    release_id: strOrNull(raw.release_id),
  }
}

/** Null when nothing in it can be asked: the comment is then read as words. */
function askOf(v: unknown): Ask | null {
  const raw = obj(v)
  const items = arr(raw?.questions)
    .map(obj)
    .filter((q): q is Raw => !!q && !!str(q.question).trim())
    .map((q) => ({
      header: str(q.header),
      question: str(q.question).trim(),
      multi: q.multi_select === true,
      options: arr(q.options)
        .map(obj)
        .filter((o): o is Raw => !!o && !!str(o.label))
        .map((o) => ({
          label: str(o.label),
          description: str(o.description).trim(),
          recommended: o.recommended === true,
        })),
      // Left out by the worker while it is true.
      free: q.free_text !== false,
    }))
  if (!raw || !items.length) return null
  return {
    session_id: str(raw.session_id),
    items,
    why: str(obj(raw.about)?.why).trim(),
    asked_at: num(raw.asked_at),
  }
}

const OUTCOMES: readonly string[] = ['answered', 'dismissed', 'withdrawn', 'expired_default', 'not_delivered']

function commentOf(raw: Raw): Comment | null {
  if (typeof raw.id !== 'string' || !raw.id) return null
  const answer = obj(raw.answer)
  const outcome = str(answer?.outcome)
  return {
    id: raw.id,
    parent_id: strOrNull(raw.parent_id),
    body: str(raw.body),
    author: str(raw.author, 'user') || 'user',
    owner: strOrNull(raw.owner),
    created_at: str(raw.created_at),
    question: askOf(raw.question),
    answer: answer
      ? { text: str(answer.answer_text), outcome: (OUTCOMES.includes(outcome) ? outcome : 'unknown') as Outcome }
      : null,
    recorded_by: strOrNull(raw.recorded_by),
  }
}

/** A question as `question::list` gives it, while it is open and asks something. */
function openAskOf(v: unknown): OpenAsk | null {
  const raw = obj(v)
  const inner = obj(raw?.comment)
  const comment = inner && commentOf(inner)
  const ticket = strOrNull(inner?.ticket_id)
  if (!raw || !comment || !ticket || raw.state !== 'open') return null
  return openAsk(comment, ticket)
}

/** The open question a comment asks, or null (words, a choice written down, nothing to answer). */
export function openAsk(comment: Comment, ticketId: string): OpenAsk | null {
  if (!comment.question || comment.recorded_by) return null
  const asked = comment.question.asked_at || Date.parse(comment.created_at)
  return {
    ...comment.question,
    asked_at: Number.isNaN(asked) ? 0 : asked,
    id: comment.id,
    ticket_id: ticketId,
    author: comment.author,
    owner: comment.owner ?? null,
  }
}

function activityOf(raw: Raw): Activity | null {
  if (typeof raw.id !== 'string' || !raw.id || typeof raw.type !== 'string') return null
  return {
    id: raw.id,
    seq: num(raw.seq),
    type: raw.type,
    actor: str(raw.actor, 'user') || 'user',
    owner: strOrNull(raw.owner),
    at: str(raw.at),
    changes: arr(raw.changes)
      .map(obj)
      .filter((c): c is Raw => !!c && typeof c.field === 'string')
      .map((c) => ({ field: c.field as string, from: c.from, to: c.to })),
    comment_id: strOrNull(raw.comment_id),
  }
}

/** The questions of a ticket that no reply closed yet, the oldest first (kanban/src/questions.rs `open_questions`). */
export function openIn(comments: readonly Comment[]): Comment[] {
  const closed = new Set(comments.filter((c) => c.answer).map((c) => c.parent_id))
  return comments.filter((c) => c.question && !c.recorded_by && !closed.has(c.id))
}

export function ticketOf(v: unknown): Ticket | null {
  const raw = obj(v)
  const summary = raw && summaryOf(raw)
  if (!raw || !summary) return null
  const comments = each(raw.comments, commentOf)
  const parent = obj(raw.parent)
  const progress = obj(raw.progress)
  const claim = obj(raw.claim)
  const activity = each(raw.activity, activityOf)
  const waited_by = Array.isArray(raw.waited_by) ? tiesOf(raw.waited_by) : null
  return {
    ...summary,
    comment_count: comments.length,
    open_questions: openIn(comments).length,
    description: str(raw.description),
    created_by: str(raw.created_by, 'user') || 'user',
    claim: claim?.by ? { by: str(claim.by), owner: strOrNull(claim.owner), at: str(claim.at) } : null,
    comments,
    activity,
    parent: parent ? briefOf(parent) : null,
    children: each(raw.children, briefOf),
    progress: { done: num(progress?.done), total: num(progress?.total) },
    criteria: each(raw.criteria, criterionOf),
    steps: each(obj(raw.plan)?.steps, stepOf),
    waited_by,
    waited_more: Math.max(0, num(raw.waited_by_total) - (waited_by?.length ?? 0)),
    activity_total: Math.max(num(raw.activity_total), activity.length),
  }
}

/** `user` is the person, on a ticket and as who wrote on it: a profile of that name can't be told apart from them. */
export function agentsOf(v: unknown): Agent[] {
  return each(obj(v)?.agents, (raw) =>
    typeof raw.id === 'string' && raw.id && raw.id !== 'user'
      ? { id: raw.id, name: str(raw.name) || raw.id, color: strOrNull(raw.color) }
      : null,
  )
}

/** A name made of one lowercase word (`ana`) reads as a name. */
const capital = (name: string) => name.charAt(0).toUpperCase() + name.slice(1)

export function peopleOf(v: unknown): People {
  const raw = obj(v) ?? {}
  return {
    team: raw.team === true,
    admin: raw.admin === true,
    link: strOrNull(raw.team_link),
    people: each(raw.people, (p) => {
      if (typeof p.id !== 'string' || !p.id) return null
      const name = str(p.name) || p.id
      const shown = str(p.display_name) || name
      return {
        id: p.id,
        name,
        label: shown === name ? capital(name) : shown,
        you: p.you === true,
        host: p.host === true,
        admin: p.admin === true,
        connected: p.connected === true,
        active: p.active !== false,
      }
    }),
    invites: each(raw.invites, (i) =>
      typeof i.id === 'string' && i.id
        ? {
            id: i.id,
            name: str(i.name),
            anyone: i.anyone === true,
            used: typeof i.used === 'number' ? i.used : 0,
            expires_at: str(i.expires_at),
          }
        : null,
    ),
  }
}

export function remoteOf(v: unknown): Remote | null {
  const raw = obj(obj(v)?.remote)
  if (!raw) return null
  return {
    host: str(raw.host),
    user: strOrNull(raw.user),
    connected: raw.connected === true,
    error: strOrNull(raw.error),
    code: strOrNull(raw.code),
  }
}

const KINDS: readonly string[] = ['assigned', 'question', 'mention', 'reply', 'comment']

export function inboxOf(v: unknown): Inbox {
  const raw = obj(v) ?? {}
  return {
    unread: num(raw.unread),
    team_error: strOrNull(raw.team_error),
    notices: each(raw.notices, (n) =>
      typeof n.id === 'string' && n.id && typeof n.ticket_key === 'string' && n.ticket_key
        ? {
            id: n.id,
            kind: (KINDS.includes(str(n.kind)) ? n.kind : 'comment') as NoticeKind,
            key: n.ticket_key,
            title: str(n.ticket_title),
            text: str(n.text),
            by: str(n.by, 'user') || 'user',
            owner: strOrNull(n.owner),
            at: str(n.at),
            read: n.read === true,
            board: n.board === 'team' ? 'team' : 'local',
          }
        : null,
    ),
  }
}

/** Who leads a run of an agent kit: what tells it from a project, as in the worker's overview (`kind: "run"`). */
const RUN_LEADS: readonly string[] = ['deepwork', 'workflow']

export function projectsOf(v: unknown): Project[] {
  return each(v, (raw) =>
    typeof raw.id === 'string' && raw.id
      ? {
          id: raw.id,
          name: str(raw.name) || raw.id,
          color: strOrNull(raw.color),
          lead: strOrNull(raw.lead),
          run: RUN_LEADS.includes(str(raw.lead).trim()),
          archived: raw.status === 'archived' || !!strOrNull(raw.archived_at),
          total: num(raw.total),
          done: num(raw.done),
        }
      : null,
  )
}

export function releasesOf(v: unknown): Release[] {
  return each(v, (raw) =>
    typeof raw.id === 'string' && raw.id
      ? {
          id: raw.id,
          name: str(raw.name) || raw.id,
          target_at: strOrNull(raw.target_at),
          released: !!strOrNull(raw.released_at),
          status: str(raw.status, 'planned'),
          total: num(raw.total),
          done: num(raw.done),
        }
      : null,
  )
}

function columnsOf(v: unknown): Column[] {
  return each(v, (raw) =>
    typeof raw.id === 'string' && raw.id
      ? { id: raw.id, label: str(raw.label) || raw.id, stage: strOrNull(raw.stage) }
      : null,
  )
}

export function configOf(v: unknown): Config {
  const raw = obj(v) ?? {}
  const columns = columnsOf(raw.columns)
  return {
    columns,
    priorities: strings(raw.priorities),
    default_status: str(raw.default_status) || columns[0]?.id || '',
    done_status: str(raw.done_status) || columns[columns.length - 1]?.id || '',
    canceled_status: strOrNull(raw.canceled_status),
    id_prefix: str(raw.id_prefix),
  }
}

/** `rowsOf`: the cards of a column, read beforehand (`readBoard`). */
export function boardOf(v: unknown, rowsOf = (column: Raw) => summariesOf(column.tickets)): BoardRead {
  const raw = obj(v) ?? {}
  const config = configOf(raw)
  // A row whose status is not its column's would be drawn in the wrong lane, and one twice on the board
  // (two columns) stays in the first: both are skipped, and a total the worker did not give counts what is left.
  const seen = new Set<string>()
  const columns = each(raw.columns, (c) => {
    if (typeof c.id !== 'string' || !c.id) return null
    const rows = rowsOf(c).filter((t) => t.status === c.id && !t.deleted_at && !seen.has(t.id))
    for (const t of rows) seen.add(t.id)
    return {
      id: c.id,
      label: str(c.label) || c.id,
      stage: strOrNull(c.stage),
      rows,
      total: Math.max(num(c.total), rows.length),
    }
  })
  return {
    ...config,
    columns,
    ticket_count: num(raw.ticket_count),
    as_of: str(raw.as_of) || str(raw.updated_at),
    projects: projectsOf(raw.projects),
    releases: releasesOf(raw.releases),
    milestones: each(raw.milestones, milestoneOf),
  }
}

/** Cards read in one turn, and the pause before the next: each turn has a deadline, and a touch can come between two. */
const CARDS_A_TURN = 400
const PAUSE = 1
export const pause = () => new Promise<void>((done) => setTimeout(done, PAUSE))

/** Cards of each column in the first part of a whole board, and of all the columns together in each one after it. */
const FIRST_PART = 100
const PART = 1000

/**
 * Every card. A board of thousands comes in parts: read from one answer it is the longest step of all, and one that
 * grows with the board. Parts that name the same newest write are parts of one board. When something was written
 * between two of them they are asked for once more, and then the whole of it at once. `live`: whether it still counts.
 */
async function wholeBoard(live: () => boolean, tries = 2): Promise<unknown> {
  const first = tries ? obj(await inZone('board::get', { limit: FIRST_PART })) : null
  if (!first || !str(first.as_of)) return inZone('board::get', {})
  const columns = objs(first.columns)
  const cards = new Map(columns.map((c) => [c.id, arr(c.tickets)]))
  for (let have = FIRST_PART; live(); ) {
    const long = columns.filter((c) => num(c.total) > have).map((c) => str(c.id))
    if (!long.length) break
    const limit = Math.ceil(PART / long.length)
    const part = obj(await inZone('board::get', { statuses: long, offset: have, limit }))
    if (part?.as_of !== first.as_of) return wholeBoard(live, tries - 1)
    for (const c of objs(part?.columns)) cards.get(c.id)?.push(...arr(c.tickets))
    have += limit
  }
  return { ...first, columns: columns.map((c) => ({ ...c, tickets: cards.get(c.id) })) }
}

/** A board of thousands, read a few hundred cards at a time. */
async function readBoard(v: unknown): Promise<BoardRead> {
  const ready = new Map<Raw, Summary[]>()
  let room = CARDS_A_TURN
  let paused = false
  for (const column of arr(obj(v)?.columns).map(obj)) {
    if (!column) continue
    const tickets = arr(column.tickets)
    const rows: Summary[] = []
    for (let at = 0; at < tickets.length; ) {
      if (!room) {
        await pause()
        paused = true
        room = CARDS_A_TURN
      }
      const some = tickets.slice(at, at + room)
      rows.push(...summariesOf(some))
      // What the board and a search ask of every card at once is worked out here, a few hundred at a time.
      for (const t of rows.slice(-some.length)) {
        movedAt(t)
        soughtIn(t)
      }
      at += some.length
      room -= some.length
    }
    ready.set(column, rows)
  }
  if (paused) await pause()
  const read = boardOf(v, (column) => ready.get(column) ?? [])
  // What the screens make of thousands is a step of its own too.
  if (paused) await pause()
  return read
}

export function linksOf(v: unknown): Links {
  const raw = obj(v) ?? {}
  return { mentions: summariesOf(raw.mentions), mentioned_by: summariesOf(raw.mentioned_by) }
}

/** A `kanban::on-change` payload, or null when it is neither a ticket's event nor one that names none. */
export function changeOf(v: unknown): ChangeEvent | null {
  const raw = obj(v)
  if (!raw || typeof raw.event !== 'string') return null
  const board: Which = raw.board === 'team' ? 'team' : 'local'
  if (WITHOUT_TICKET.includes(raw.event))
    return { event: raw.event, board, at: str(raw.at), ticket: null, from: null, comment: null, activity: null }
  const ticketRaw = obj(raw.ticket)
  const ticket = ticketRaw && summaryOf(ticketRaw)
  if (!ticket) return null
  // The status change of this very write (its activity entry is stamped with the event's time).
  const activity = activityOf(obj(raw.activity) ?? {})
  const status = activity?.at === str(raw.at) ? activity.changes.find((c) => c.field === 'status') : undefined
  return {
    event: raw.event,
    board,
    at: str(raw.at),
    ticket,
    from: status ? strOrNull(status.from) : null,
    comment: commentOf(obj(raw.comment) ?? {}),
    activity,
  }
}

// ── Calls ───────────────────────────────────────────────────────────────────

export const CALL_TIMEOUT_MS = 30_000
/** Joining a team this machine was removed from takes the server a while. */
const JOIN_TIMEOUT_MS = 90_000
/** Rows of each column in the first board read, and per page after. */
export const FIRST_PAGE = 50
export const NEXT_PAGE = 100
/** Open questions per read, and the most the app holds. */
const ASKS_PAGE = 200
const MOST_ASKS = 1000

/** The board calls are about. */
let about: Which = 'local'
export const setBoard = (which: Which): void => {
  about = which
}

/**
 * What no board is named for: what is of this machine whichever one is on screen, the search by key, which looks on
 * both, and what is of one ticket, project or milestone, which goes where that is. A page of its own, a widget on Home
 * and a write that the person left behind don't follow the board on screen.
 */
const UNNAMED =
  /^((agent|inbox|team|config|milestone|overview)::|ticket::(lookup|get|update|move|delete|restore|links|criterion)$|(question::answer|comment::create|project::agents)$)/
/** The lists that answer for both boards unless told which one. */
const OF_BOTH = /^(project::list|release::list|member::.*)$/

/** The payload with the board it is about: a call that names none is about this machine's. */
function onBoard(fn: string, payload: JsonObject, which: Which): JsonObject {
  if (UNNAMED.test(fn)) return payload
  if (which === 'team') return { ...payload, board: 'team' }
  return OF_BOTH.test(fn) ? { ...payload, board: 'local' } : payload
}

/**
 * Calls `kanban::<fn>` with an explicit timeout, and settles at that timeout
 * on its own too: the UI state behind a call must recover even when the host
 * does not enforce it. A late answer is dropped.
 */
function call(
  fn: string,
  fields: JsonObject = {},
  which: Which = about,
  timeoutMs = CALL_TIMEOUT_MS,
): Promise<unknown> {
  const payload = onBoard(fn, fields, which)
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new IiiError('timeout', "The engine didn't answer in time")), timeoutMs)
    iii.call(`kanban::${fn}`, payload, { timeoutMs }).then(
      (value) => {
        clearTimeout(timer)
        resolve(value)
      },
      (err: unknown) => {
        clearTimeout(timer)
        reject(err)
      },
    )
  })
}

/** An answer that doesn't say what became of what was asked for: it may have been done. */
export class Unsaid extends Error {}

/** A write's ticket, or a failure in words when the worker answered something else. */
async function written(fn: string, payload: JsonObject): Promise<Ticket> {
  const ticket = ticketOf(await call(fn, { ...payload, actor: 'user' }))
  if (!ticket) throw new Error("The kanban worker didn't return the ticket")
  return ticket
}

/** A timezone the worker didn't know: its days are UTC's then. */
let refusedZone: string | null = null
const zoned = (): JsonObject => (iii.env.timeZone === refusedZone ? {} : { zone: iii.env.timeZone })
/** The timezone the worker's days are in. */
export const zoneOfDays = (): string => (iii.env.timeZone === refusedZone ? 'Etc/UTC' : iii.env.timeZone)

/** An answer whose days are the person's. */
async function inZone(fn: string, payload: JsonObject, which: Which = about): Promise<unknown> {
  const theirs = zoned()
  try {
    return await call(fn, { ...payload, ...theirs }, which)
  } catch (err) {
    // Of several that went at once each is told no: all of them ask again.
    if (!theirs.zone || !(err instanceof Error) || !/\bzone must be\b/.test(err.message)) throw err
    refusedZone = str(theirs.zone)
    return call(fn, payload, which)
  }
}

/** How far the worker's clock is ahead of this device's, by the last answer that says what time it is there. */
let ahead = 0
/** Now, by the worker's clock: what is compared with a time it wrote. */
export const workerNow = (): number => Date.now() + ahead

/** How many agents a project may have at once, by the rules that start them. */
export interface AgentsChange {
  from: number
  to: number
  rules: { agent: string; from: number; to: number }[]
}

export const kanban = {
  /** The team's board of this machine; null without one. */
  remote: () => call('config::info').then(remoteOf),
  people: (which?: Which) => call('member::list', {}, which).then(peopleOf),
  /**
   * The link to send: for one person, and it works once, or without a name for whoever has it. An older worker makes
   * only the invite in it.
   */
  invite: async (name: string | null, which: Which) => {
    const made = obj(await call('member::invite', name ? { name } : {}, which))
    const invite = str(made?.link) || str(made?.invite)
    if (!invite) throw new Error("The kanban worker didn't return the invite")
    return invite
  },
  /** A member, or an open invite by its id. */
  removeMember: (who: string, which: Which) => call('member::remove', { who }, which).then(peopleOf),
  /** `name` only with an invite for anybody, and empty lets the engine offer its own user's. */
  join: (invite: string, name?: string) =>
    call('team::join', name ? { invite, name } : { invite }, about, JOIN_TIMEOUT_MS),
  inbox: () => call('inbox::list', { limit: 50 }).then(inboxOf),
  markRead: (what: { ids: string[] } | { up_to: string }) => call('inbox::read', what),
  /**
   * Every project, or one with its chart; `agents`: as it would be with that many. `before`: what it said last; what it
   * says again is the very same object.
   */
  overview: async (
    project: string | null,
    agents?: number,
    before?: Overview,
    which: Which = about,
  ): Promise<Overview> => {
    // One project says which board it is on by itself.
    const of: JsonObject = project
      ? { project, ...(agents ? { agents } : {}) }
      : which === 'team'
        ? { board: which }
        : {}
    const read = overviewOf(await inZone('overview::get', of), before)
    if (!read) throw new Error("The kanban worker's answer can't be read")
    ahead = read.now - Date.now()
    return read
  },
  /** Changes how many agents work on a project at once, or (`dry`) says what that would change. */
  agentsOf: async (project: string, agents: number, dry: boolean): Promise<AgentsChange> => {
    const raw = obj(await call('project::agents', { project, agents, ...(dry ? { dry_run: true } : {}) }))
    return {
      from: num(raw?.from),
      to: num(raw?.to),
      rules: arr(raw?.rules)
        .map(obj)
        .filter((r): r is Raw => !!r)
        .map((r) => ({ agent: str(r.agent), from: num(r.from), to: num(r.to) })),
    }
  },
  /** Makes, changes, completes, opens again or deletes a milestone; which one, and what, is in `payload`. */
  milestone: async (what: 'create' | 'update' | 'complete' | 'reopen' | 'delete', payload: JsonObject): Promise<Raw> =>
    obj(await call(`milestone::${what}`, payload)) ?? {},
  /** What a milestone's own page needs besides what the overview says. */
  milestoneText: async (id: string): Promise<string> =>
    str(obj(await call('milestone::get', { milestone: id }))?.description),
  /** The project of a milestone, whether or not it is archived. */
  projectOfMilestone: async (id: string): Promise<string | null> =>
    strOrNull(obj(await call('milestone::get', { milestone: id }, 'local'))?.project_id),
  /** The person says it is met, or not any more: they need no proof, whoever else does. */
  criterion: (id: string, criterion: string, met: boolean) =>
    call('ticket::criterion', { id, criterion, met, actor: 'user' }),
  createProject: async (payload: JsonObject): Promise<Project> => {
    const [project] = projectsOf([await call('project::create', payload)])
    if (!project) throw new Error("The kanban worker didn't return the project")
    return project
  },
  config: () => call('config::info').then(configOf),
  /** The board, `limit` rows per column (none = every row, for as long as it is `live`). */
  board: (limit?: number, live = () => true) =>
    (limit ? inZone('board::get', { limit }) : wholeBoard(live)).then(readBoard),
  page: (status: string, offset: number, limit = NEXT_PAGE) =>
    call('ticket::list', { status, offset, limit }).then((v) => {
      const raw = obj(v) ?? {}
      const rows = summariesOf(raw.tickets).filter((t) => t.status === status && !t.deleted_at)
      return { rows, total: Math.max(num(raw.total), offset + rows.length) }
    }),
  ticket: async (id: string) => {
    const ticket = ticketOf(await call('ticket::get', { id }))
    if (!ticket) throw new Error(`No ticket matches ${id}`)
    return ticket
  },
  /** The ticket `key` names, a deleted one too, and the board it is on, or null when there is none. */
  lookup: async (key: string): Promise<{ key: string; board: Which } | null> => {
    const found = arr(obj(await call('ticket::lookup', { keys: [key], include_deleted: true }))?.tickets)
    const ticket = obj(found[0])
    const known = strOrNull(ticket?.key)
    return known ? { key: known, board: ticket?.board === 'team' ? 'team' : 'local' } : null
  },
  links: (id: string) => call('ticket::links', { id }).then(linksOf),
  agents: () => call('agent::list').then(agentsOf),
  /**
   * Every open question, the newest first. A worker with more than `MOST_ASKS` of them has something else wrong; one
   * without the function has none to show.
   */
  asks: async (): Promise<OpenAsk[]> => {
    const byId = new Map<string, OpenAsk>()
    let cursor: string | null = null
    do {
      const raw: Raw | null = obj(
        await call('question::list', { state: 'open', limit: ASKS_PAGE, ...(cursor ? { cursor } : {}) }),
      )
      const page = arr(raw?.questions).map(openAskOf)
      for (const ask of page) if (ask && !byId.has(ask.id)) byId.set(ask.id, ask)
      const next = strOrNull(raw?.cursor)
      cursor = page.length && next !== cursor ? next : null
    } while (cursor && byId.size < MOST_ASKS)
    return [...byId.values()]
  },
  /**
   * Answers a question; `answers` null = the agent decides. Resolves with how the harness closed it, and rejects with
   * `Unsaid` when what came back doesn't say.
   */
  answer: async (ask: Pick<OpenAsk, 'id' | 'ticket_id'>, answers: AskAnswer[] | null): Promise<Outcome> => {
    const raw = obj(
      await call('question::answer', {
        ticket_id: ask.ticket_id,
        comment_id: ask.id,
        ...(answers ? { answers: answers as unknown as JsonObject[] } : { dismissed: true }),
        user: 'user',
      }),
    )
    const outcome = str(raw?.outcome)
    if (!OUTCOMES.includes(outcome)) throw new Unsaid("The kanban worker didn't say how the question ended")
    return outcome as Outcome
  },
  projects: (which?: Which) =>
    call('project::list', { include_archived: true }, which).then((v) => projectsOf(obj(v)?.projects)),
  releases: () => call('release::list').then((v) => releasesOf(obj(v)?.releases)),
  create: (payload: JsonObject) => written('ticket::create', payload),
  update: (id: string, patch: JsonObject) => written('ticket::update', { id, ...patch }),
  /** `index` absent = the end of the column. */
  move: (id: string, status: string, index?: number) =>
    written('ticket::move', index === undefined ? { id, status } : { id, status, index }),
  remove: (id: string) => written('ticket::delete', { id }),
  restore: (id: string) => written('ticket::restore', { id }),
  comment: async (ticketId: string, body: string, parentId: string | null) => {
    const raw = obj(await call('comment::create', { ticket_id: ticketId, body, parent_id: parentId, author: 'user' }))
    const ticket = ticketOf(raw?.ticket)
    if (!ticket) throw new Error("The kanban worker didn't return the ticket")
    return ticket
  },
}

/**
 * Observes `kanban::on-change` with args `{ ticket: 'summary' }` (observe
 * first, read after `ready`); an observer that fails is reported and left
 * inactive. A delivery that is not a change the app can read goes to `bad`.
 */
export function listen(
  handler: (event: ChangeEvent) => void,
  bad?: () => void,
): Unsubscribe & { ready: Promise<boolean> } {
  const off = iii.on(CHANGE_FN, { args: { ticket: 'summary', events: [...EVENTS] } }, (payload) => {
    const event = changeOf(payload)
    if (event) handler(event)
    else bad?.()
  })
  let left = false
  const ready = off.ready.then(
    () => true,
    (err: unknown) => {
      // Left before it began, as a page that goes at once does: a host says "cancelled", and nothing is wrong.
      if (!left) iii.reportError(err)
      return false
    },
  )
  const leave = () => {
    left = true
    off()
  }
  return Object.assign(leave, { ready })
}

/** Hears that something asks for one's attention; the inbox says what. */
export function listenNotices(handler: () => void): Unsubscribe {
  const off = iii.on(NOTICE_FN, {}, handler)
  off.ready.catch((err: unknown) => iii.reportError(err))
  return () => off()
}
