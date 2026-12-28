/**
 * The items of the ticket's List, under its head: the description in pieces,
 * what done means, the subtasks, the tickets tied to it (when no side shows
 * them) and the conversation, long comments folded. Each is an item, so the
 * host composes only what is on screen. Pure: no `iii`.
 */

import { conversation, type TalkRow, type Who } from './activity'
import type { Brief, Column, Summary, Ticket } from './api'
import { folded, pieces } from './blocks'
import { doneMeans } from './checklist'
import { statusLabel } from './format'
import { type LinkedTicket, linkTicketKeys } from './links'
import { childOrder } from './rules'
import { type Block, blockOf, type Stage } from './stages'

/** Subtasks listed before "Show all". */
export const SUBTASKS_SHOWN = 8

/**
 * One item. `kind` picks the template: 0 changes, 1 a comment, 2 a piece of
 * the description, 3 the rest (a heading with its count, one thing done
 * means, a ticket, a note, the subtasks' buttons, changes on one line), whose
 * parts show by their `is…`/`has…` fields.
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
    isRow: false,
    block: [],
    hasButtons: false,
    hasAll: false,
    hasAdd: false,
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
  /** Comments shown whole although long. */
  expanded: ReadonlySet<string>
  /** Changes listed one by one. */
  unfolded: ReadonlySet<string>
  allSubtasks: boolean
  /** The ticket takes writes now (live, online, nothing in flight). */
  editable: boolean
}

export function ticketItems(input: ItemsInput): Item[] {
  const { ticket: t, linked } = input
  const items: Item[] = []

  const means = doneMeans(t.description)
  const words = means ? means.rest : t.description
  if (words.trim())
    pieces(words).forEach((piece, i) => {
      items.push({ key: `@d${i}`, kind: 2, text: linkTicketKeys(piece, linked) })
    })
  else if (!means) items.push(other('@d-none', { isNote: true, note: 'No description yet.' }))

  if (means) {
    const { criteria } = means
    items.push(heading('@done', 'Done means', `${criteria.filter((c) => c.met).length} of ${criteria.length}`))
    criteria.forEach((c, i) => {
      items.push(
        other(`@c${i}`, {
          isCriterion: true,
          criterion: linkTicketKeys(c.text, linked),
          metIcon: c.met ? 'circle-check' : 'circle-dashed',
          metTone: c.met ? 'default' : 'faint',
          met: c.met ? 'Met' : 'Not met yet',
        }),
      )
    })
  }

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

  if (input.links.length) {
    items.push(heading('@links', 'Tied to it'))
    for (const l of input.links) items.push(row(`@l:${l.ticket.id}`, l.ticket, l.relation, input))
  }

  items.push(heading('@talk', 'Conversation'))
  const rows = conversation(t, input.columns, input.who, !t.deleted_at, input.unfolded)
  if (!rows.length) items.push(other('@talk-none', { isNote: true, note: 'Nobody has said anything yet.' }))
  for (const r of rows) {
    if (r.kind === 0) {
      items.push(r.isRun ? other(r.key, { ...r, kind: 3 }) : r)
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
