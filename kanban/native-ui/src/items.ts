/**
 * The items of the ticket's List, under its head: the description in pieces,
 * what done means, the plan, the milestones and the tickets tied to it (when
 * no side shows them), the subtasks and the conversation, long comments folded. Each is an item, so the
 * host composes only what is on screen. Pure: no `iii`.
 */

import type { Block, Hue, Part, RingArc, RoadWords } from '@iii-dev/native-ui'
import { conversation, type TalkRow, type Who } from './activity'
import type { Brief, Column, Criterion as Said, Summary, Ticket } from './api'
import { folded, pieces } from './blocks'
import { type Criterion, doneMeans } from './checklist'
import { dateOf } from './days'
import { statusLabel } from './format'
import { type LinkedTicket, linkTicketKeys } from './links'
import type { Milestone } from './overview'
import { blocksOf, MOST_ARCS, milestoneSaid, type When } from './progress'
import { planWords } from './rows'
import { childOrder } from './rules'
import { blockOf, isOpen, type Stage } from './stages'
import type { Tie } from './ties'

/** Subtasks listed before "Show all". */
export const SUBTASKS_SHOWN = 8

/**
 * One item. `kind` picks the template: 0 what it is part of, how far it is and
 * what it waits for (the ring, a milestone, a ticket tied to it), 1 a comment, 2 a piece of the description, 3 the
 * rest (a heading with its count, one thing done means or step of the plan, a
 * ticket, a note, the subtasks' buttons, changes on one line). Their parts
 * show by their `is…`/`has…` fields.
 */
export interface Item extends Partial<Omit<TalkRow, 'key' | 'kind'>> {
  key: string
  kind: 0 | 1 | 2 | 3
  /** A long comment showing its start; `canFold`: one shown whole that can fold again. */
  folded?: boolean
  canFold?: boolean
  // kind 3
  isHeading?: boolean
  heading?: string
  hasCount?: boolean
  count?: string
  isNote?: boolean
  note?: string
  isCriterion?: boolean
  criterion?: string
  metIcon?: string
  metTone?: string
  met?: string
  /** One the worker keeps: its id, whether it is met, and whether the person can say so. */
  point?: string
  isPoint?: boolean
  checked?: boolean
  free?: boolean
  /** How it is known: at the end of the line, or under it on a phone. */
  proof?: string
  hasProof?: boolean
  isUnder?: boolean
  /** Where to see it. */
  link?: string
  /** What done means can be written here. */
  canEdit?: boolean
  isRow?: boolean
  block?: Block[]
  stage?: string
  rowKey?: string
  rowTitle?: string
  rowTone?: string
  rowNote?: string
  /** The ticket key a row opens. */
  open?: string
  hasButtons?: boolean
  hasAll?: boolean
  allText?: string
  hasAdd?: boolean
  /** Changes on one line: `isRun` when there are several, and a touch lists them. */
  isChange?: boolean
  // kind 0, both: hue, and count (what a screen reader says of the ring, or of the blocks)
  isRing?: boolean
  parts?: Part[]
  total?: number
  arcs?: RingArc[]
  unit?: string
  inside?: string
  hasInside?: boolean
  outside?: string
  hasOutside?: boolean
  // A ticket it comes after, or one that waits for it: heading (which of the two), text (its title), open, metIcon,
  // metTone and met (its mark), note, and
  isTie?: boolean
  /** The person can take it away: the ticket's id. */
  tie?: string
  hasTie?: boolean
  // A milestone: heading, note (how it goes), metIcon and metTone (its mark), and
  isMilestone?: boolean
  milestone?: string
  n?: number
  blocks?: Block[]
  hasBlocks?: boolean
  /** The block of this ticket. */
  own?: string
  road?: RoadWords
  hasRoad?: boolean
  roadLabel?: string
  from?: number | null
  due?: number | null
  lands?: number | null
}

/** A kind 3 item: every part it does not name is off (a missing field would read as visible). */
function other(key: string, fields: Partial<Item>): Item {
  return {
    key,
    kind: 3,
    isHeading: false,
    heading: '',
    hasCount: false,
    count: '',
    isNote: false,
    note: '',
    isCriterion: false,
    criterion: '',
    isPoint: false,
    checked: false,
    free: false,
    hasProof: false,
    isUnder: false,
    canEdit: false,
    isRow: false,
    block: [],
    hasButtons: false,
    hasAll: false,
    hasAdd: false,
    isChange: false,
    isRun: false,
    ...fields,
  }
}

const heading = (key: string, words: string, count = '') =>
  other(key, { isHeading: true, heading: words, hasCount: !!count, count })

export interface TicketLink {
  ticket: Summary
  relation: string
}

export interface ItemsInput {
  ticket: Ticket
  columns: readonly Column[]
  stages: ReadonlyMap<string, Stage>
  done: string
  canceled: string | null
  who: Who
  /** The tickets the text may link to. */
  linked: readonly LinkedTicket[]
  /** The linked tickets to list here: none while a side of the page lists them. */
  links: readonly TicketLink[]
  /** What it comes after and what comes after it (`tieItems`): none while a side lists them. */
  ties: readonly Item[]
  /** Comments shown whole although long. */
  expanded: ReadonlySet<string>
  /** Changes listed one by one. */
  unfolded: ReadonlySet<string>
  allSubtasks: boolean
  /** The ticket takes writes now (live, online, nothing in flight). */
  editable: boolean
  wide: boolean
  /** The ring, the steps and the milestones to list here: none while a side of the page shows them. */
  steps: readonly StepSaid[]
  milestones: readonly Milestone[]
  ring: Item | null
  hue: Hue
  when: When
}

/** A step of the plan, as it is said: one that waits for the person is theirs. */
export interface StepSaid {
  id: string
  title: string
  state: 'done' | 'doing' | 'todo' | 'waits'
  end: string
}

/** The steps of a ticket's plan, each with when it was done: the time today, else the day. */
export function stepsSaid(t: Pick<Ticket, 'steps'>, waits: boolean, { calendar, today }: When): StepSaid[] {
  return t.steps.map((s) => {
    const at = Date.parse(s.at ?? '')
    const day = calendar.day(at)
    const mine = s.state === 'doing' && waits
    const known = !Number.isNaN(at) && s.state !== 'todo'
    return {
      id: s.id,
      title: s.title,
      state: mine ? 'waits' : s.state,
      end: mine ? 'you' : known ? (day === today ? calendar.time(at) : dateOf(day, today)) : '',
    }
  })
}
const STEP_MARKS: Record<StepSaid['state'], [icon: string, tone: string, words: string]> = {
  done: ['circle-check', 'default', 'Done'],
  doing: ['circle-dot', 'default', 'Being done'],
  waits: ['hand', 'attention', 'Waits for you'],
  todo: ['circle-dashed', 'faint', 'To do'],
}

export function ticketItems(input: ItemsInput): Item[] {
  const { ticket: t, linked } = input
  const items: Item[] = []

  // What the worker keeps is what done means; a list in the description is that until it does.
  const means = t.criteria.length ? null : doneMeans(t.description)
  const words = means ? means.rest : t.description
  if (words.trim())
    pieces(words).forEach((piece, i) => {
      items.push({ key: `@d${i}`, kind: 2, text: linkTicketKeys(piece, linked) })
    })
  else if (!means) items.push(other('@d-none', { isNote: true, note: 'No description yet.' }))

  if (input.ring) items.push(input.ring)
  const points = pointsOf(t)
  if (points.length) {
    const count = `${points.filter((c) => c.met).length} of ${points.length}`
    items.push({ ...heading('@done', 'Done means', count), canEdit: !means && input.editable })
    points.forEach((c, i) => {
      if (!('id' in c)) {
        const [metIcon, metTone, met] = c.met
          ? ['circle-check', 'default', 'Met']
          : ['circle-dashed', 'faint', 'Not met yet']
        const criterion = linkTicketKeys(c.text, linked)
        items.push(other(`@c${i}`, { isCriterion: true, criterion, metIcon, metTone, met }))
        return
      }
      const proof = c.proof?.text ?? ''
      items.push(
        other(`@c${c.id}`, {
          isPoint: true,
          point: c.id,
          criterion: c.text,
          checked: c.met,
          free: input.editable,
          proof,
          link: c.proof?.link ?? '',
          hasProof: !!proof && input.wide,
          isUnder: !!proof && !input.wide,
        }),
      )
    })
  }

  if (input.steps.length) {
    items.push(heading('@plan', 'Plan', t.plan ? planWords(t.plan) : ''))
    for (const { id, title, state, end } of input.steps) {
      const [metIcon, metTone, met] = STEP_MARKS[state]
      items.push(
        other(`@p${id}`, { isCriterion: true, criterion: title, metIcon, metTone, met, proof: end, hasProof: !!end }),
      )
    }
  }
  for (const m of input.milestones) items.push(milestoneItem(m, t.id, input.hue, input.when))

  if (!t.parent_id && t.children.length) {
    const inOrder = childOrder(t.children, input.done, input.canceled)
    const shown = input.allSubtasks ? inOrder : inOrder.slice(0, SUBTASKS_SHOWN)
    items.push(heading('@sub', 'Subtasks', `${t.progress.done} of ${t.progress.total}`))
    for (const child of shown) items.push(row(`@s:${child.id}`, child, statusLabel(input.columns, child.status), input))
    const more = !input.allSubtasks && inOrder.length > SUBTASKS_SHOWN
    if (more || input.editable)
      items.push(
        other('@sub-more', {
          hasButtons: true,
          hasAll: more,
          allText: `Show all ${inOrder.length}`,
          hasAdd: input.editable,
        }),
      )
  }

  if (input.links.length || input.ties.length) {
    items.push(heading('@links', 'Tied to it'), ...input.ties)
    for (const l of input.links) items.push(row(`@l:${l.ticket.id}`, l.ticket, l.relation, input))
  }

  items.push(heading('@talk', 'Conversation'))
  const rows = conversation(t, input.columns, input.who, !t.deleted_at, input.unfolded)
  if (!rows.length) items.push(other('@talk-none', { isNote: true, note: 'Nobody has said anything yet.' }))
  for (const r of rows) {
    if (r.kind === 0) {
      items.push(other(r.key, { ...r, kind: 3, isChange: true }))
      continue
    }
    const start = folded(r.text)
    const isFolded = start !== null && !input.expanded.has(r.comment)
    items.push({
      ...r,
      text: linkTicketKeys(isFolded ? (start as string) : r.text, linked),
      folded: isFolded,
      canFold: start !== null && !isFolded,
    })
  }
  return items
}

/**
 * The tickets it comes after, and the ones that come after it, the last line saying how many the worker left out. A
 * check says which are done; one that was canceled says so. `free`: the person can take the first ones away.
 */
export function tieItems(
  t: Ticket,
  stages: ReadonlyMap<string, Stage>,
  columns: readonly Column[],
  free: boolean,
): Item[] {
  const over = !!t.deleted_at || !isOpen(stages.get(t.status))
  const item = (tie: Tie, side: string, words: string, own: boolean): Item => {
    const done = tie.stage === 'done'
    return {
      key: `@${side}:${tie.id}`,
      kind: 0,
      isRing: false,
      isMilestone: false,
      isTie: true,
      heading: words,
      text: tie.title || tie.key,
      open: tie.key,
      metIcon: done ? 'circle-check' : 'corner-down-right',
      metTone: done ? 'default' : 'muted',
      met: done ? 'Done' : '',
      note: tie.stage === 'canceled' ? (columns.find((c) => stages.get(c.id) === 'canceled')?.label ?? 'Canceled') : '',
      tie: tie.id,
      hasTie: own && free,
    }
  }
  return [
    ...t.after.map((a) => item(a, 'after', `After ${a.key}`, true)),
    ...(t.waited_by ?? []).map((w) =>
      item(w, 'by', `${w.key} ${over || w.done ? 'comes after' : 'waits for'} this one`, false),
    ),
    ...(t.waited_more ? [other('@by-more', { isNote: true, note: `and ${t.waited_more} more` })] : []),
  ]
}

/** What done means of it: what the worker keeps, else the list in its description. */
const pointsOf = (t: Ticket): readonly (Criterion | Said)[] =>
  t.criteria.length ? t.criteria : (doneMeans(t.description)?.criteria ?? [])

/** One of its milestones, with this ticket marked in it. */
export function milestoneItem(m: Milestone, own: string, hue: Hue, when: When): Item {
  const blocks = blocksOf(m)
  const { label, health, due, lands, road } = milestoneSaid(m, when)
  return {
    key: `@m${m.id}`,
    kind: 0,
    isRing: false,
    isMilestone: true,
    isTie: false,
    milestone: m.id,
    heading: m.name,
    n: m.n,
    note: health.text,
    metIcon: health.icon,
    metTone: health.tone,
    hue,
    count: label,
    blocks: blocks ?? [],
    hasBlocks: !!blocks,
    own,
    road: { due, lands },
    hasRoad: !!road,
    roadLabel: road,
    from: m.start,
    due: m.due,
    lands: m.lands,
  }
}

/** What done means of a ticket, inside, and the steps of its plan around it; null where it has neither. */
export function ringItem(t: Ticket, steps: readonly StepSaid[], hue: Hue): Item | null {
  // As the worker counts them: a list of the description is only read.
  const points = t.criteria
  const met = points.filter((c) => c.met).length
  if (!points.length && !steps.length) return null
  const inside = points.length ? `${met} of ${points.length} met` : ''
  const outside = t.plan && steps.length ? planWords(t.plan) : ''
  return {
    key: '@ring',
    kind: 0,
    isRing: true,
    isMilestone: false,
    isTie: false,
    hue,
    count: [inside, outside].filter(Boolean).join(', '),
    parts: met ? [{ state: 'done', value: met }] : [],
    // With nothing inside, the middle counts the steps.
    text: String(points.length ? met : steps.filter((s) => s.state === 'done').length),
    unit: `/${points.length || steps.length}`,
    total: points.length || 1,
    arcs:
      steps.length > MOST_ARCS
        ? []
        : steps.map((s) => ({
            id: s.id,
            label: s.title,
            total: 1,
            parts: s.state === 'todo' ? [] : [{ state: s.state === 'doing' ? 'doing' : 'done', value: 1 }],
            ...(s.state === 'waits' && { tone: 'attention' as const }),
          })),
    inside,
    hasInside: !!inside,
    outside,
    hasOutside: !!outside,
  }
}

/** A ticket named by another: its stage as a block, its key and title, and a word on it. */
function row(key: string, t: Brief | Summary, note: string, { stages, columns }: ItemsInput): Item {
  const stage = stages.get(t.status)
  const over = stage === 'done' || stage === 'canceled'
  return other(key, {
    isRow: true,
    block: blockOf(stage, 'none'),
    stage: statusLabel(columns, t.status),
    rowKey: t.key,
    rowTitle: t.title || t.key,
    rowTone: over ? 'muted' : 'default',
    rowNote: note,
    open: t.key,
  })
}
