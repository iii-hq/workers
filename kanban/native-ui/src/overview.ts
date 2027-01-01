/**
 * What `kanban::overview::get` answers (kanban/src/overview.rs): every
 * project at once, with its milestones, its pace and the day it lands, what
 * waits for the person, who works and what happened. The dates, the paces and
 * the states are the worker's: nothing here works one out. Pure: no `iii`.
 */

import type { OpenAsk } from './api'
import { guessed, type Offsets, offsetsOf } from './days'
import { again, arr, countOf, each, num, numOrNull, obj, type Raw, str, strOrNull } from './read'
import { type Tie, tiesOf } from './ties'

/** The state of a ticket, whatever its column is called. */
export type Part = 'done' | 'review' | 'doing' | 'todo'
export const PARTS: readonly Part[] = ['done', 'review', 'doing', 'todo']

export type Counts = Record<Part, number> & { total: number }

/** A ticket of a milestone, as one block of it. */
export interface Piece {
  id: string
  key: string
  title: string
  stage: Part
  /** It has a question for the person. */
  ask: boolean
  /** Somebody works on it now. */
  live: boolean
  /** The tickets it comes after. */
  after: Tie[]
}

export type MilestoneState = 'planned' | 'active' | 'ready' | 'completed'

export interface Milestone {
  id: string
  project_id: string
  /** Its place in the project, from 1. */
  n: number
  name: string
  state: MilestoneState
  counts: Counts
  /** Epoch ms: when it starts, the end of the day it is due and of the one it lands. */
  start: number | null
  due: number | null
  lands: number | null
  /** Days late (above 0) or early (below); null with nothing to compare. */
  off_days: number | null
  completed_at: number | null
  /** Tickets that are open again after it was completed. */
  reopened: number
  for_you: number
  /** Its tickets; null when the answer had no room for them. */
  tickets: Piece[] | null
}

export interface State {
  code: 'late' | 'early' | 'on_time' | 'quiet' | 'done' | 'none'
  days: number
  quiet_days: number
  why: string
}

export interface ProjectRow {
  id: string
  name: string
  color: string | null
  lead: string | null
  /** One run of an agent kit, not a product. */
  run: boolean
  counts: Counts
  for_you: number
  /** Tickets done on each of the last 14 days and in each of the last 8 weeks, now last. */
  days: number[]
  weeks: number[]
  pace: number | null
  before: number | null
  working: number
  /** How many agents the dispatch runs at once; null when no rule names the project. */
  limit: number | null
  state: State
  due: number | null
  lands: { at: number; low: number; high: number } | null
  milestones: Milestone[]
}

export interface TicketRef {
  id: string
  key: string
  title: string
  priority: string
  stage: Part | null
  status: string
  assignee: string | null
  criteria: { met: number; total: number }
}

/** One thing that waits for the person. */
export interface Need {
  kind: 'ask' | 'ready' | 'yours'
  ticket: TicketRef
  project_id: string | null
  who: string
  /** On a team's board, whose agent `who` is. */
  owner: string | null
  /** Epoch ms. */
  at: number
  title: string
  /** `YYYY-MM-DD`. */
  due: string | null
  /** Its question, as `question::answer` takes it; null unless the kind is ask. */
  ask: OpenAsk | null
  /** Other questions of the same ask: only the ticket can answer it. */
  more: number
}

export interface Working {
  session_id: string
  who: string
  owner: string | null
  ticket: TicketRef
  project_id: string | null
  milestone_id: string | null
  doing: string
  since: number | null
  plan: PlanCount | null
}

/** How far a plan is, and what is being done of it. */
export interface PlanCount {
  done: number
  total: number
  doing: string | null
}

export interface Recent {
  at: number
  kind: string
  who: string
  owner: string | null
  ticket: TicketRef | null
  milestone: { id: string; name: string } | null
  project_id: string | null
}

/** A project's tickets by day, from the day that begins at `from`; `ahead` begins with today. */
export interface Burn {
  from: number
  scope: number[]
  done: number[]
  ahead: number[]
  low: number[]
  high: number[]
}

export interface Overview {
  /** Of a team's board: how many agents work on its projects is for the machine that has it. */
  ofTeam?: true
  /** Epoch ms. */
  now: number
  offsets: Offsets
  projects: ProjectRow[]
  for_you: Need[]
  working: Working[]
  recent: Recent[]
  this_week: number
  last_week: number
  by_day: number[]
  burn: Burn | null
  left_out: { for_you: number; projects: number; working: number }
  /** Taken from the answer for every project, until the one for this project comes. */
  partial?: boolean
}

const NO_COUNTS: Counts = { done: 0, review: 0, doing: 0, todo: 0, total: 0 }

function countsOf(v: unknown): Counts {
  const raw = obj(v)
  if (!raw) return NO_COUNTS
  const parts = {
    done: countOf(raw.done),
    review: countOf(raw.review),
    doing: countOf(raw.doing),
    todo: countOf(raw.todo),
  }
  return { ...parts, total: parts.done + parts.review + parts.doing + parts.todo }
}

const stageOf = (v: unknown): Part | null => PARTS.find((p) => p === v) ?? null

const pieceOf = (raw: Raw): Piece | null =>
  typeof raw.id === 'string' && raw.id
    ? {
        id: raw.id,
        key: str(raw.key),
        title: str(raw.title),
        stage: stageOf(raw.stage) ?? 'todo',
        ask: raw.ask === true,
        live: raw.live === true,
        after: tiesOf(raw.after),
      }
    : null

const STATES: readonly string[] = ['planned', 'active', 'ready', 'completed']

export function milestoneOf(raw: Raw): Milestone | null {
  if (typeof raw.id !== 'string' || !raw.id) return null
  return {
    id: raw.id,
    project_id: str(raw.project_id),
    n: countOf(raw.n),
    name: str(raw.name) || raw.id,
    state: (STATES.includes(str(raw.state)) ? raw.state : 'planned') as MilestoneState,
    counts: countsOf(raw.counts),
    start: numOrNull(raw.start),
    due: numOrNull(raw.due),
    lands: numOrNull(raw.lands),
    off_days: numOrNull(raw.off_days),
    completed_at: numOrNull(raw.completed_at),
    reopened: countOf(raw.reopened),
    for_you: countOf(raw.for_you),
    tickets: Array.isArray(raw.tickets) ? each(raw.tickets, pieceOf) : null,
  }
}

const CODES: readonly string[] = ['late', 'early', 'on_time', 'quiet', 'done']

function stateOf(v: unknown): State {
  const raw = obj(v)
  const code = str(raw?.code)
  return {
    code: (CODES.includes(code) ? code : 'none') as State['code'],
    days: countOf(raw?.days),
    quiet_days: countOf(raw?.quiet_days),
    why: str(raw?.why),
  }
}

/** `read`, for a list of which some may be the ones it read last. */
const againOf = <T extends { id: string }>(before: readonly T[] | undefined, read: (raw: Raw, was?: T) => T | null) => {
  const had = new Map(before?.map((x) => [x.id, x]))
  return (raw: Raw) => {
    const was = had.get(str(raw.id))
    return again(raw, was, () => read(raw, was))
  }
}

function projectOf(raw: Raw, was?: ProjectRow): ProjectRow | null {
  if (typeof raw.id !== 'string' || !raw.id) return null
  const lands = obj(raw.lands)
  const at = numOrNull(lands?.at)
  return {
    id: raw.id,
    name: str(raw.name) || raw.id,
    color: strOrNull(raw.color),
    lead: strOrNull(raw.lead),
    run: raw.kind === 'run',
    counts: countsOf(raw.counts),
    for_you: countOf(raw.for_you),
    days: arr(raw.days).map(countOf),
    weeks: arr(raw.weeks).map(countOf),
    pace: numOrNull(obj(raw.pace)?.per_week),
    before: numOrNull(obj(raw.pace)?.before),
    working: countOf(obj(raw.agents)?.working),
    limit: numOrNull(obj(raw.agents)?.limit),
    state: stateOf(raw.state),
    due: numOrNull(raw.due),
    lands: at === null ? null : { at, low: numOrNull(lands?.low) ?? at, high: numOrNull(lands?.high) ?? at },
    milestones: each(raw.milestones, againOf(was?.milestones, milestoneOf)),
  }
}

function refOf(v: unknown): TicketRef | null {
  const raw = obj(v)
  if (!raw || typeof raw.id !== 'string' || !raw.id || typeof raw.key !== 'string' || !raw.key) return null
  const criteria = obj(raw.criteria)
  return {
    id: raw.id,
    key: raw.key,
    title: str(raw.title),
    priority: str(raw.priority),
    stage: stageOf(raw.stage),
    status: str(raw.status),
    assignee: strOrNull(raw.assignee),
    criteria: { met: countOf(criteria?.met), total: countOf(criteria?.total) },
  }
}

const NEEDS: readonly string[] = ['ask', 'ready', 'yours']

function needOf(v: unknown): Need | null {
  const raw = obj(v)
  const ticket = refOf(raw?.ticket)
  if (!raw || !ticket || !NEEDS.includes(str(raw.kind))) return null
  const at = num(raw.at)
  const q = obj(raw.question)
  const id = str(q?.comment_id)
  const ask = q &&
    id && {
      id,
      ticket_id: ticket.id,
      author: str(raw.who),
      session_id: '',
      asked_at: at,
      why: str(q.context),
      items: [
        {
          header: str(q.header),
          question: str(q.text) || str(raw.title),
          multi: q.multi_select === true,
          free: q.free_text !== false,
          options: arr(q.options)
            .map(obj)
            .filter((o): o is Raw => !!str(o?.label))
            .map((o) => ({ label: str(o.label), description: str(o.detail), recommended: o.advised === true })),
        },
      ],
    }
  return {
    kind: raw.kind as Need['kind'],
    ticket,
    project_id: strOrNull(raw.project_id),
    who: str(raw.who),
    owner: strOrNull(raw.owner),
    at,
    title: str(raw.title) || ticket.title,
    due: strOrNull(raw.due),
    ask: ask || null,
    more: countOf(q?.more),
  }
}

/** A plan as a card counts it, or with its steps as a whole ticket has it; null when it has none. */
export function planOf(v: unknown): PlanCount | null {
  const raw = obj(v)
  const steps = arr(raw?.steps).map((s) => obj(s)?.state)
  const doneSteps = steps.filter((s) => s === 'done').length
  const [done, total] = steps.length ? [doneSteps, steps.length] : [countOf(raw?.done), countOf(raw?.total)]
  return total ? { done, total, doing: strOrNull(raw?.doing) } : null
}

function workingOf(v: unknown): Working | null {
  const raw = obj(v)
  const ticket = refOf(raw?.ticket)
  if (!raw || !ticket) return null
  return {
    session_id: str(raw.session_id),
    who: str(raw.who),
    owner: strOrNull(raw.owner),
    ticket,
    project_id: strOrNull(raw.project_id),
    milestone_id: strOrNull(raw.milestone_id),
    doing: str(raw.doing),
    since: numOrNull(raw.since),
    plan: planOf(raw.plan),
  }
}

function recentOf(v: unknown): Recent | null {
  const raw = obj(v)
  const ticket = refOf(raw?.ticket)
  const m = obj(raw?.milestone)
  const milestone = m && strOrNull(m.id) ? { id: str(m.id), name: str(m.name) } : null
  if (!raw || (!ticket && !milestone)) return null
  return {
    at: num(raw.at),
    kind: str(raw.kind),
    who: str(raw.who),
    owner: strOrNull(raw.owner),
    ticket,
    milestone,
    project_id: strOrNull(raw.project_id),
  }
}

function burnOf(v: unknown): Burn | null {
  const raw = obj(v)
  const from = numOrNull(raw?.from)
  const scope = arr(raw?.scope).map(num)
  const done = arr(raw?.done).map(num)
  if (!raw || from === null || !scope.length || scope.length !== done.length) return null
  const ahead = arr(raw.ahead).map(num)
  const [low, high] = [arr(raw.low).map(num), arr(raw.high).map(num)]
  const sure = low.length === ahead.length && high.length === ahead.length
  return { from, scope, done, ahead, low: sure ? low : ahead, high: sure ? high : ahead }
}

const read = <T>(v: unknown, one: (v: unknown) => T | null): T[] =>
  arr(v)
    .map(one)
    .filter((x): x is Awaited<T> & T => x !== null)

/** Null when it is not an answer at all. */
/** `before`: the answer to the same question that came last; what it says again is the very same object. */
export function overviewOf(v: unknown, before?: Overview): Overview | null {
  const raw = obj(v)
  const now = numOrNull(raw?.now)
  if (!raw || now === null) return null
  const projects = each(raw.projects, againOf(before?.projects, projectOf))
  const burn = burnOf(raw.burn)
  const done = obj(raw.done)
  const left = obj(raw.left_out)
  // An instant that begins or ends a day tells the zone, to a worker that doesn't say it.
  const edges = projects.flatMap((p) => [p.due, p.lands?.at ?? null, ...p.milestones.map((m) => m.start)])
  const edge = burn?.from ?? edges.find((at) => at !== null) ?? null
  return {
    ...(raw.board === 'team' && { ofTeam: true as const }),
    now,
    offsets: offsetsOf(raw.offsets) ?? guessed(edge),
    projects,
    for_you: read(raw.for_you, needOf),
    working: read(raw.working, workingOf),
    recent: read(raw.recent, recentOf),
    this_week: countOf(done?.this_week),
    last_week: countOf(done?.last_week),
    by_day: arr(done?.by_day).map(countOf),
    burn,
    left_out: { for_you: countOf(left?.for_you), projects: countOf(left?.projects), working: countOf(left?.working) },
  }
}

/** What the answer for every project says of one of them: there at once, while its own is read. */
export function partOf(o: Overview | undefined, id: string): Overview | undefined {
  const row = o?.projects.find((p) => p.id === id)
  if (!o || !row) return undefined
  const its = (x: { project_id: string | null }) => x.project_id === id
  return {
    ...o,
    projects: [row],
    for_you: o.for_you.filter(its),
    working: o.working.filter(its),
    recent: o.recent.filter(its),
    burn: null,
    left_out: { for_you: 0, projects: 0, working: 0 },
    partial: true,
  }
}
