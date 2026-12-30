/**
 * A ticket as the List item its templates bind to: every string and every
 * on/off it shows, computed here (a template has no `Show`, and the host
 * formats nothing). One shape for a card of the board, a row of the list and
 * a row beside a ticket. Pure: no `iii`.
 */

import type { Block, Hue } from '@iii-dev/native-ui'
import type { OpenAsk, Summary } from './api'
import { headline, quickAnswers } from './asks'
import { movedAt } from './board'
import { isChangedSinceVisit, type MatchContext } from './filters'
import { cut, pillIcon, priorityLabel, priorityRank, projectHue } from './format'
import { faceHue, type Place } from './look'
import type { Milestone, Need, PlanCount, Working } from './overview'
import { blocksOf, milestoneSaid, needTitle, type When } from './progress'
import { blockOf, isOpen, type Stage, squareOf } from './stages'
import { afterWords } from './ties'

export interface TicketRow {
  /** The ticket's id: the List key, and what a drop names. */
  key: string
  /** 0 a ticket, 1 one that asks the person, 2 a section's title, 3 a milestone over its tickets. */
  kind: 0 | 1 | 2 | 3
  status: string
  ticketKey: string
  title: string
  titleTone: string
  block: Block[]
  stage: string
  /** The line under the title: what waits, what an agent put on it, whose subtask it is. */
  line: string
  lineIcon: string
  lineTone: string
  hasLine: boolean
  hasLineIcon: boolean
  /** The mark of what waits, or comes after another, in a list. */
  nowIcon: string
  hasNowIcon: boolean
  /** Somebody is at work on it: the mark turns. */
  busy: boolean
  /** Every thing done means is met, and only the person is missing. */
  ready: boolean
  /** The steps of its plan. */
  plan: Block[]
  planWords: string
  hasPlan: boolean
  /** The numbers of the milestones it is in, the first two, and how many more. */
  n0: number | null
  n1: number | null
  nMore: string
  hasN0: boolean
  hasN1: boolean
  hasMore: boolean
  pinHue: string
  /** Where the lane isn't the column and there is no other milestone to say: the column. */
  state: string
  hasState: boolean
  /** On a phone, a ticket that is ready can be approved where it is. */
  acts: boolean
  /** The milestone it is in, when it is only one; `No milestone` where a project has some. */
  milestone: string
  /** What happens now, in the list: what waits, or the column. */
  now: string
  nowTone: string
  waits: boolean
  /** What stands under the title in a narrow row: `In review, Backend Engineer`. */
  under: string
  /** When it was asked, or moved last. */
  at: number | null
  hasAt: boolean
  /** Only what is high or urgent is marked. */
  priority: string
  priorityIcon: string
  priorityTone: string
  hasPriority: boolean
  who: string
  whoName: string
  whoIcon: string
  whoHue: string
  nobody: boolean
  somebody: boolean
  project: string
  square: Block[]
  hasProject: boolean
  subs: string
  hasSubs: boolean
  changed: boolean
  selected: boolean
  chosen: boolean
  /** Tickets are being chosen: a box stands before the row. */
  picking: boolean
  // Only where something waits: the answers of its question, on a card.
  ask?: string
  a0?: string
  a1?: string
  a2?: string
  hasA0?: boolean
  hasA1?: boolean
  hasA2?: boolean
  k0?: string
  k1?: string
  k2?: string
  l0?: boolean
  l1?: boolean
  l2?: boolean
  /** No answer is on its way. */
  free?: boolean
  /** Answered on the ticket: too many answers for a card, or words. */
  opens?: boolean
  // Only in a section's title.
  heading?: string
  headingTone?: string
  count?: string
}

export interface RowContext {
  /** Agents and, on a team's board, its people. */
  agents: ReadonlyMap<string, { name: string; color: string | null; person?: boolean }>
  projects: ReadonlyMap<string, { name: string; color: string | null }>
  columns: ReadonlyMap<string, string>
  stages: ReadonlyMap<string, Stage>
  priorities: readonly string[]
  /** The board shows one project: a card doesn't say whose it is. */
  oneProject: boolean
  milestones: ReadonlyMap<string, Place>
  /** The person's own day. */
  today: number
  /** What a card can't show under its column's title: the milestone of the column, and that it says the state. */
  under?: { milestone: string | null }
  /** A ready ticket says Approve and Send it back. */
  acts?: boolean
  // What a ticket looks up; a change here touches only the rows it is about.
  match: MatchContext
  /** Ticket id → key: a parent the app does not hold is not named. */
  keys: ReadonlyMap<string, string>
  /** Parent id → its subtasks; null while the board is partial (the counts would be short). */
  subs: ReadonlyMap<string, { done: number; total: number }> | null
  asks: ReadonlyMap<string, readonly OpenAsk[]>
  /** Ticket id → how many of its open questions wait for somebody else of the team. */
  others?: ReadonlyMap<string, number>
  /** Ticket id → what waits for the person in it, besides a question; and who is at work on it. */
  needs: ReadonlyMap<string, Need>
  work: ReadonlyMap<string, Working>
  /** Question id → the answer on its way. */
  sending: ReadonlyMap<string, string>
  selected: string | null
  chosen: ReadonlySet<string>
  picking?: boolean
  /** The rows stand under their columns' titles: they don't say the column again. */
  titled?: boolean
}

const BLANK: Omit<TicketRow, 'key'> = {
  kind: 0,
  status: '',
  ticketKey: '',
  title: '',
  titleTone: 'default',
  block: [],
  stage: '',
  line: '',
  lineIcon: 'corner-down-right',
  lineTone: 'muted',
  hasLine: false,
  hasLineIcon: false,
  nowIcon: 'hand',
  hasNowIcon: false,
  busy: false,
  ready: false,
  plan: [],
  planWords: '',
  hasPlan: false,
  n0: null,
  n1: null,
  nMore: '',
  hasN0: false,
  hasN1: false,
  hasMore: false,
  pinHue: 'none',
  state: '',
  hasState: false,
  acts: false,
  milestone: '',
  now: '',
  nowTone: 'muted',
  waits: false,
  under: '',
  at: null,
  hasAt: false,
  priority: '',
  priorityIcon: 'signal-high',
  priorityTone: 'default',
  hasPriority: false,
  who: '',
  whoName: '',
  whoIcon: 'bot',
  whoHue: 'none',
  nobody: false,
  somebody: false,
  project: '',
  square: [],
  hasProject: false,
  subs: '',
  hasSubs: false,
  changed: false,
  selected: false,
  chosen: false,
  picking: false,
}

export const sectionRow = (id: string, title: string, count: string, waits: boolean): TicketRow => ({
  ...BLANK,
  key: `@${id}`,
  kind: 2,
  heading: title,
  headingTone: waits ? 'attention' : 'default',
  count,
})

/** A milestone over its tickets in the list: how much of it is done and how it goes. */
export function milestoneRow(m: Milestone, hue: Hue, now: When): TicketRow {
  const { count, label, due, health } = milestoneSaid(m, now)
  const blocks = blocksOf(m)
  return {
    ...BLANK,
    key: `@${m.id}`,
    kind: 3,
    ticketKey: m.id,
    heading: m.name,
    count,
    n0: m.n,
    hasN0: true,
    pinHue: hue,
    plan: blocks ?? [],
    hasPlan: !!blocks,
    planWords: label,
    line: health.text,
    lineIcon: health.icon,
    lineTone: health.tone,
    under: due ? `${count}, d${due.slice(1)}` : count,
    project: m.state === 'completed' ? '' : due,
  }
}

/** Said when a ticket has an open question and the app doesn't have its words. */
export const WAITS = 'Waits for your answer'

/** The most steps of a plan that a card has room for. */
const STEPS = 12

/** A plan as blocks: what is done, the step it is at, and what comes. */
export function planBlocks({ done, total, doing }: PlanCount): Block[] {
  const scale = Math.max(1, total / STEPS)
  return Array.from({ length: Math.min(total, STEPS) }, (_, i) => ({
    state: (i + 1) * scale <= done ? 'done' : i * scale <= done && doing ? 'doing' : 'todo',
  }))
}
export const planWords = ({ done, total }: PlanCount) =>
  done < total ? `Step ${done + 1} of ${total}` : `${total === 1 ? '1 step' : `All ${total} steps`} done`

/** What the row says is going on, before what it is part of: what waits for the person, who works, what it comes after. */
function goingOn(t: Summary, need: Need | undefined, work: Working | undefined, today: number, open: boolean) {
  if (need?.kind === 'ready')
    return { words: `Ready for you, ${t.met.met} of ${t.met.total} met`, icon: 'circle-check', at: need.at }
  if (need) return { words: needTitle(need, '', today), icon: 'flag', at: 0 }
  if (work) return { words: work.doing || t.plan?.doing || 'Being worked on', icon: '', at: work.since ?? 0 }
  const after = open && afterWords(t.after)
  return after ? { words: after, icon: 'corner-down-right', at: 0 } : null
}

export function ticketRow(t: Summary, ctx: RowContext): TicketRow {
  const ask = ctx.asks.get(t.id)?.[0]
  const asks = !!ask || t.open_questions > (ctx.others?.get(t.id) ?? 0)
  const need = asks ? undefined : ctx.needs.get(t.id)
  const work = ctx.work.get(t.id)
  const stage = ctx.stages.get(t.status)
  const going = asks ? null : goingOn(t, need, work, ctx.today, isOpen(stage))
  const waits = asks || !!need
  const column = ctx.columns.get(t.status) ?? t.status
  const project = t.project_id ? ctx.projects.get(t.project_id) : undefined
  const hue = projectHue(project?.color)
  const rank = priorityRank(t.priority, ctx.priorities)
  const agent = t.assignee ? ctx.agents.get(t.assignee) : undefined
  const mine = t.assignee === 'user'
  const name = agent?.name ?? t.assignee ?? ''
  const owner = t.assignee_owner
  // Two of a team can have an agent of the same name.
  const theirs = owner && owner !== 'user' && owner !== t.assignee ? ` · ${ctx.agents.get(owner)?.name ?? owner}` : ''
  const who = mine ? 'You' : `${name}${theirs}`
  const parent = t.parent_id ? ctx.keys.get(t.parent_id) : undefined
  const subs = ctx.subs?.get(t.id)
  const question = going?.words ?? (ask ? cut(headline(ask), 200) : WAITS)
  const says = asks || !!going
  // A number says which milestone only where there is one project.
  const placed = (ctx.oneProject ? t.milestone_ids : [])
    .flatMap((id) => ctx.milestones.get(id) ?? [])
    .sort((a, b) => a.n - b.n)
  const others = placed.filter((m) => m.id !== ctx.under?.milestone)
  const pill = t.pills[0]
  const calm = parent ? `Part of ${parent}` : (pill?.text ?? '')
  const at = movedAt(t)
  return {
    ...BLANK,
    key: t.id,
    kind: asks ? 1 : 0,
    status: t.status,
    ticketKey: t.key,
    title: t.title || t.key,
    titleTone: isOpen(stage) ? 'default' : 'muted',
    block: blockOf(stage, hue),
    stage: column,
    line: says ? question : calm,
    lineIcon: going?.icon || (parent || !pill ? 'corner-down-right' : pillIcon(pill.icon)),
    lineTone: waits ? 'attention' : 'muted',
    hasLine: says || !!calm,
    hasLineIcon: !!going?.icon || (!says && !!calm),
    nowIcon: going?.icon || 'hand',
    hasNowIcon: waits || !!going?.icon,
    busy: !!going && !going.icon,
    ready: need?.kind === 'ready',
    plan: t.plan ? planBlocks(t.plan).map((b) => (hue === 'none' ? b : { ...b, hue })) : [],
    planWords: t.plan ? planWords(t.plan) : '',
    // Beside who works on it: what waits says what for, and the rest stands still.
    hasPlan: !!t.plan && !!going && !going.icon,
    n0: others[0]?.n ?? null,
    n1: others[1]?.n ?? null,
    nMore: others.length > 2 ? `+${others.length - 2}` : '',
    hasN0: others.length > 0,
    hasN1: others.length > 1,
    hasMore: others.length > 2,
    pinHue: hue,
    state: column,
    hasState: !!ctx.under && !others.length,
    acts: !!ctx.acts && need?.kind === 'ready',
    milestone: placed.length === 1 ? placed[0].name : placed.length || !t.project_id ? '' : 'No milestone',
    now: says ? question : column,
    nowTone: waits ? 'attention' : 'muted',
    waits,
    under: says
      ? question
      : [ctx.titled ? '' : column, who || 'Nobody yet', ctx.oneProject ? '' : (project?.name ?? '')]
          .filter(Boolean)
          .join(', '),
    at: ask?.asked_at || going?.at || (Number.isNaN(at) ? null : at),
    hasAt: !!ask || !!going?.at,
    priority: rank < 0 ? '' : `${priorityLabel(t.priority)} priority`,
    priorityIcon: rank ? 'signal-high' : 'triangle-alert',
    priorityTone: rank ? 'default' : 'danger',
    hasPriority: rank >= 0,
    who: who || 'Nobody yet',
    // An Avatar with a name and no colour picks one from it: the person's stays plain.
    whoName: mine ? '' : who,
    whoIcon: mine || agent?.person ? 'user-round' : 'bot',
    whoHue: mine ? 'none' : faceHue(name, agent?.color),
    nobody: !t.assignee,
    somebody: !!t.assignee,
    project: project?.name ?? '',
    square: squareOf(hue),
    hasProject: !ctx.oneProject && !!project,
    subs: subs ? `${subs.done} of ${subs.total}` : '',
    hasSubs: !!subs && subs.total > 0,
    changed: isChangedSinceVisit(t, ctx.match),
    selected: ctx.selected === t.key,
    chosen: ctx.chosen.has(t.id),
    picking: ctx.picking === true,
    ...(asks ? answersRow(ask, ask && ctx.sending.get(ask.id)) : null),
  }
}

/** The answers as buttons, the agent's own advice the filled one; the one on its way turns, the others wait. */
function answersRow(ask: OpenAsk | undefined, going: string | undefined): Partial<TicketRow> {
  const quick = ask ? quickAnswers(ask) : null
  const label = (i: number) => quick?.[i]?.label ?? ''
  const kind = (i: number) => (quick?.[i]?.recommended ? 'primary' : 'secondary')
  const turns = (i: number) => !!going && going === label(i)
  return {
    ask: ask?.id ?? '',
    a0: label(0),
    a1: label(1),
    a2: label(2),
    hasA0: !!label(0),
    hasA1: !!label(1),
    hasA2: !!label(2),
    k0: kind(0),
    k1: kind(1),
    k2: kind(2),
    l0: turns(0),
    l1: turns(1),
    l2: turns(2),
    free: !going,
    opens: !quick,
  }
}

/**
 * `rowOf(ticket, ctx, base)`: the row it had while the ticket, `base` (what
 * every row shares) and its own lookups stay the same, so a write that
 * touches one ticket computes one row. `rowOf.prune(ids)` forgets the tickets
 * nothing shows any more.
 */
export function createRowCache(): ((t: Summary, ctx: RowContext, base: object) => TicketRow) & {
  prune(ids: ReadonlySet<string>): void
  size(): number
} {
  /** What a row looked up: one of these changed, and it is computed again. */
  interface Entry {
    ticket: Summary
    base: object
    ask: OpenAsk | undefined
    going: string | undefined
    need: Need | undefined
    work: Working | undefined
    parent: string | undefined
    done: number
    total: number
    titled: boolean | undefined
    acts: boolean | undefined
    others: number
    row: TicketRow
  }
  const cache = new Map<string, Entry>()
  const rowOf = (ticket: Summary, ctx: RowContext, base: object): TicketRow => {
    const { id } = ticket
    const stats = ctx.subs?.get(id)
    const ask = ctx.asks.size ? ctx.asks.get(id)?.[0] : undefined
    const going = ask && ctx.sending.get(ask.id)
    const need = ctx.needs.get(id)
    const work = ctx.work.get(id)
    const parent = ticket.parent_id ? ctx.keys.get(ticket.parent_id) : undefined
    const done = stats?.done ?? 0
    const total = stats?.total ?? 0
    const changed = isChangedSinceVisit(ticket, ctx.match)
    const selected = ctx.selected === ticket.key
    const chosen = ctx.chosen.size > 0 && ctx.chosen.has(id)
    const picking = ctx.picking === true
    const { titled, acts } = ctx
    const others = ctx.others?.get(id) ?? 0
    const hit = cache.get(id)
    if (
      !hit ||
      hit.ticket !== ticket ||
      hit.base !== base ||
      hit.ask !== ask ||
      hit.going !== going ||
      hit.need !== need ||
      hit.work !== work ||
      hit.parent !== parent ||
      hit.done !== done ||
      hit.total !== total ||
      hit.titled !== titled ||
      hit.acts !== acts ||
      hit.others !== others
    ) {
      const row = ticketRow(ticket, ctx)
      cache.set(id, { ticket, base, ask, going, need, work, parent, done, total, titled, acts, others, row })
      return row
    }
    // Only a mark on it changed: all of them can at once (choose all), so the words aren't worked out again.
    const { row } = hit
    if (row.changed !== changed || row.selected !== selected || row.chosen !== chosen || row.picking !== picking)
      hit.row = { ...row, changed, selected, chosen, picking }
    return hit.row
  }
  return Object.assign(rowOf, {
    prune(ids: ReadonlySet<string>) {
      for (const id of cache.keys()) if (!ids.has(id)) cache.delete(id)
    },
    size: () => cache.size,
  })
}
