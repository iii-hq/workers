/**
 * Messages the harness holds (`queued[].held`): they waited in the queue when
 * it started again, and go on only when the person says so.
 */

import type { QueuedMessagePreview } from '@/lib/backend/types'
import { parseFileMentions } from '@/lib/file-mentions'
import { isClearCommand, withoutGoalCommand } from '@/lib/slash-commands'
import type { Attachment, Message, UserMessage } from '@/types/chat'
import type { QueuedStripRow } from './QueuedStrip'
import { isPersonQueuedRow } from './queued-strip'

/**
 * Whether an edit can be saved into the queued message as it stands. Files,
 * mentions and skills are read into a message while it is sent, so one that
 * has any, before or after the edit, is sent anew. So is a `/goal`: only a
 * send sets one.
 */
export function editsInPlace(
  draft: Pick<UserMessage, 'content' | 'attachments'>,
  edit: { text: string; attachments: readonly unknown[] },
): boolean {
  const plain = (text: string) =>
    !text.includes('/skill:') &&
    parseFileMentions(text).length === 0 &&
    withoutGoalCommand(text) === text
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
 * drafts, and the held rows it knows only from the harness (after a reload, or
 * from another device) when they are text alone. A `/clear` has no words to
 * change.
 */
export function editableRows(
  strip: readonly QueuedStripRow[],
  drafts: readonly UserMessage[],
  server: readonly QueuedMessagePreview[],
): { id: string; text: string; attachments: Attachment[] }[] {
  const own = new Map(drafts.map((d) => [d.id, d]))
  const others = new Map(server.map((r) => [r.id, r]))
  return strip.flatMap(({ id }) => {
    const draft = own.get(id)
    if (draft) {
      return [{ id, text: draft.content, attachments: draft.attachments ?? [] }]
    }
    const row = others.get(id)
    if (!row?.held || !row.plain || isClearCommand(row.text)) return []
    const { text } = row
    return editsInPlace({ content: text }, { text, attachments: [] })
      ? [{ id, text, attachments: [] }]
      : []
  })
}

/**
 * What an idle chat shows of the queue: the held rows. One of `shown` that was
 * released and still waits stays, until its turn takes it.
 */
export function heldRows(
  rows: QueuedMessagePreview[],
  shown: readonly QueuedMessagePreview[] = [],
): QueuedMessagePreview[] {
  const kept = rows.filter(
    (row) =>
      isPersonQueuedRow(row) &&
      (row.held || shown.some((before) => before.id === row.id)),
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
  const row = (id: string, text: string, held?: boolean) => ({
    id,
    text: text || '(attachments only)',
    ...(held ? { held } : {}),
  })
  const byId = new Map(server.map((r) => [r.id, r]))
  const own = new Map(drafts.map((d) => [d.id, d]))
  const seen = new Set([...own.keys(), ...messages.map((m) => m.id)])
  const ofDrafts = drafts.map((d) => row(d.id, d.content, byId.get(d.id)?.held))
  const ofServer = server
    .filter((r) => isPersonQueuedRow(r) && !seen.has(r.id))
    .map((r) => row(r.id, r.text, r.held))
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
