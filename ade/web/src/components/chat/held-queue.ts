/**
 * Messages the harness holds (`queued[].held`): they waited in the queue when
 * it started again, and go on only when the person says so.
 */

import type { QueuedMessagePreview, SentNow } from '@/lib/backend/types'
import { parseCatalogModelKey } from '@/lib/catalog-model-key'
import { parseFileMentions } from '@/lib/file-mentions'
import { isClearCommand } from '@/lib/slash-commands'
import type {
  Attachment,
  Message,
  ModelOption,
  UserMessage,
} from '@/types/chat'
import {
  formatEffortLabel,
  getModelPresentation,
} from './model-picker-presentation'
import type { QueuedStripRow } from './QueuedStrip'
import { isPersonQueuedRow } from './queued-strip'

/** What stands for the words of a message that has none. */
export const ATTACHMENTS_ONLY = '(attachments only)'

/**
 * Whether an edit can be saved into the queued message as it stands. Files,
 * mentions and skills are read into a message while it is sent, so one that
 * has any, before or after the edit, is sent anew.
 */
export function editsInPlace(
  draft: Pick<UserMessage, 'content' | 'attachments'>,
  edit: { text: string; attachments: readonly unknown[] },
): boolean {
  const plain = (text: string) =>
    !text.includes('/skill:') && parseFileMentions(text).length === 0
  return (
    edit.text.length > 0 &&
    edit.attachments.length === 0 &&
    !draft.attachments?.length &&
    plain(draft.content) &&
    plain(edit.text)
  )
}

/**
 * What the composer can take in from the strip, in its order: this tab's
 * drafts, and the rows it knows only from the harness (after a reload, or from
 * another device) when they are text alone and can be edited in their place:
 * held ones, and in an `idle` chat those that wait for the end of a turn. A
 * `/clear` has no words to change.
 */
export function editableRows(
  strip: readonly QueuedStripRow[],
  drafts: readonly UserMessage[],
  server: readonly QueuedMessagePreview[],
  idle: boolean,
): { id: string; text: string; attachments: Attachment[] }[] {
  const own = new Map(drafts.map((d) => [d.id, d]))
  const others = new Map(server.map((r) => [r.id, r]))
  return strip.flatMap(({ id }) => {
    const draft = own.get(id)
    if (draft) {
      return [{ id, text: draft.content, attachments: draft.attachments ?? [] }]
    }
    const row = others.get(id)
    if (!row?.plain || !(row.held || (idle && row.afterTurn))) return []
    if (isClearCommand(row.text)) return []
    const { text } = row
    return editsInPlace({ content: text }, { text, attachments: [] })
      ? [{ id, text, attachments: [] }]
      : []
  })
}

/**
 * What an idle chat shows of the queue: the held rows, and those that wait for
 * the end of a turn (while a question is open, or between two turns). One of
 * `shown` that was released and still waits stays, until its turn takes it.
 */
export function heldRows(
  rows: QueuedMessagePreview[],
  shown: readonly QueuedMessagePreview[] = [],
): QueuedMessagePreview[] {
  const kept = rows.filter(
    (row) =>
      isPersonQueuedRow(row) &&
      (row.held ||
        row.afterTurn ||
        shown.some((before) => before.id === row.id)),
  )
  return kept.length === rows.length ? rows : kept
}

/**
 * The strip's rows: this tab's drafts, then the person's rows the harness has
 * besides. `order` (ids) comes first where it names a row: what is held was
 * there before what is written now.
 */
export function queuedStripRows(
  drafts: readonly UserMessage[],
  server: readonly QueuedMessagePreview[],
  messages: readonly Message[],
  order: readonly string[],
): QueuedStripRow[] {
  const row = (id: string, text: string, queued?: QueuedMessagePreview) => ({
    id,
    text: text || ATTACHMENTS_ONLY,
    ...(queued?.held ? { held: true } : {}),
    ...(queued?.unconfirmed ? { unconfirmed: true } : {}),
  })
  const byId = new Map(server.map((r) => [r.id, r]))
  const own = new Map(drafts.map((d) => [d.id, d]))
  const seen = new Set([...own.keys(), ...messages.map((m) => m.id)])
  const ofDrafts = drafts.map((d) => row(d.id, d.content, byId.get(d.id)))
  const ofServer = server
    .filter((r) => isPersonQueuedRow(r) && !seen.has(r.id))
    .map((r) => row(r.id, r.text, r))
  const rows = [...ofDrafts, ...ofServer]
  if (order.length === 0) return rows
  const places = new Map(order.map((id, index) => [id, index]))
  const place = (id: string) => places.get(id) ?? order.length
  return rows.sort((a, b) => place(a.id) - place(b.id))
}

/**
 * The order the strip keeps once messages were held: the harness's, as long
 * as it holds any. After that a row keeps its place until it is gone, also
 * while the harness has delivered it and the chat does not show it yet. A
 * `/clear` counts like a held one: what stands behind it is for the fresh
 * session.
 */
export function orderAfterRead(
  order: readonly string[],
  read: readonly QueuedMessagePreview[],
): readonly string[] {
  const ids = read.map((row) => row.id)
  if (read.some((row) => row.held || isClearCommand(row.text))) return ids
  return order.length === 0 ? order : [...new Set([...order, ...ids])]
}

/**
 * The order the person arranged here, once the queue was read again: the harness's, which
 * another tab or device may have changed since. What stands in the strip and not in the
 * harness's queue keeps its place.
 */
export function orderAfterMove(
  order: readonly string[],
  read: readonly Pick<QueuedMessagePreview, 'id'>[],
  strip: readonly string[],
): readonly string[] {
  if (order.length === 0) return order
  const next = read.map((row) => row.id)
  const known = new Set(next)
  for (const [index, id] of order.entries()) {
    if (!known.has(id) && strip.includes(id)) next.splice(index, 0, id)
  }
  return next
}

/**
 * Whether "Send now" does something for `row`. Without a turn it starts one. In
 * iii's own loop it joins the running turn, as a message that doesn't wait does
 * by itself. Another harness takes it only when it `steers`, then also one that
 * was turned away before.
 */
export function canGoNow(
  row: QueuedMessagePreview | undefined,
  running: boolean,
  harness: 'iii' | 'steers' | 'waits',
): boolean {
  if (!row) return false
  if (running && harness !== 'iii') return harness === 'steers' && !row.aloud
  return !!row.held || !!row.afterTurn
}

/**
 * What the turn of a waiting message runs on, as the picker writes it, with an effort that
 * is not the default. Nothing for one that has no turn of its own. A model that is not
 * among `options` goes by its id.
 */
export function runsOn(
  row: Pick<QueuedMessagePreview, 'model' | 'effort'> | undefined,
  options: readonly ModelOption[],
): string | undefined {
  const model = row?.model
  if (!model) return undefined
  const known =
    options.find((option) => option.id === model) ??
    // Sent without its provider.
    options.find((option) => parseCatalogModelKey(option.id)?.id === model)
  const name = known
    ? getModelPresentation(known.id, options).label
    : (parseCatalogModelKey(model)?.id ?? model)
  const effort = formatEffortLabel(row.effort ?? '')
  return effort ? `${name} · ${effort}` : name
}

/** What the person is told after "Send now"; nothing when it did what it says. */
export function sentNowNotice(sent: SentNow | null): string | null {
  switch (sent) {
    case 'joined':
    case 'started':
    case 'held':
      return null
    case 'next':
      return "the running turn can't take that message, so it goes first when the turn has ended"
    case 'unconfirmed':
      return "the agent didn't say whether it got that message, so it stays paused in the queue. Look at what the agent does before you send it again"
    case 'gone':
      return "that message doesn't wait any more: the agent has it, or it was taken out of the queue"
    default:
      return 'could not tell whether that message was sent. While it still waits, it stays in the queue'
  }
}
