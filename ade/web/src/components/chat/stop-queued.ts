/**
 * Stop with messages still queued.
 *
 * A message sent while a reply streams parks in the harness queue and
 * drains into the transcript when the turn's step ends. A Stop ends the turn
 * as cancelled, and the harness deliberately starts no new turn after it
 * (`finalize_cancelled`: "the user stopped this turn"), so a queued message
 * used to drain as a sent-looking bubble that nothing would ever answer.
 *
 * Stop means stop, so nothing the person queued is sent on its own: before
 * the stop reaches the harness, each of their still-parked messages is
 * taken back out of the queue (`harness::unqueue`) and returned to the
 * composer as a draft, with a notice saying so. A row the harness already
 * took (it drained into the running turn first) stays where it went.
 */

import { withOwnNames } from '@/lib/attachments/names'
import { shiftOffsets } from '@/lib/attachments/placement'
import type { Attachment } from '@/types/chat'

/** One of the person's queued messages, by its transcript entry id. */
export interface QueuedRow {
  id: string
  text: string
}

/**
 * Take `rows` back out of the queue, all at once, and sort them by outcome:
 * `restored` were still parked and are the composer's again; `kept` had
 * already gone to the agent (`false`); of the `unsure` nobody can tell (the
 * call failed): out of the queue, still in it, or in the chat. An answer
 * without the flag counts as taken back.
 */
export async function pullBackQueued<Row extends QueuedRow>(
  rows: readonly Row[],
  unqueue: (entryId: string) => Promise<boolean | undefined>,
): Promise<{ restored: Row[]; kept: Row[]; unsure: Row[] }> {
  const outcomes = await Promise.all(
    rows.map((row) =>
      unqueue(row.id).then(
        (removed) => (removed !== false ? 'restored' : 'kept'),
        () => 'unsure',
      ),
    ),
  )
  const those = (outcome: string) =>
    rows.filter((_, index) => outcomes[index] === outcome)
  return {
    restored: those('restored'),
    kept: those('kept'),
    unsure: those('unsure'),
  }
}

/**
 * The composer text once the pulled-back messages return: each one in the
 * order it was queued, then whatever was being typed, a blank line apart.
 * A message with only attachments adds no text.
 */
export function draftWithPulledBack(
  typed: string | undefined,
  pulled: readonly QueuedRow[],
): string {
  const parts = pulled
    .map((row) => row.text.trim())
    .filter((text) => text.length > 0)
  const current = typed?.trim()
  if (current) parts.push(current)
  return parts.join('\n\n')
}

/**
 * The files of that same draft. Each keeps its place in its own message,
 * counted from where the message now starts; the files already in the
 * composer stay with the words being typed, which come last. Two files of one
 * name can meet here; the ones that are stored come first in keeping theirs.
 */
export function filesWithPulledBack(
  attached: readonly Attachment[] | undefined,
  pulled: readonly (QueuedRow & { attachments?: readonly Attachment[] })[],
  typed = '',
): Attachment[] {
  let start = 0
  const files = pulled.flatMap((row) => {
    const at = start
    const length = row.text.trim().length
    if (length > 0) start += length + 2
    const own = row.attachments ?? []
    if (at === 0) return [...own]
    return shiftOffsets(
      own.map((a) => ({ ...a, offset: a.offset ?? 0 })),
      at,
    )
  })
  // The words being typed come back trimmed (`draftWithPulledBack`).
  const lead = typed.length - typed.trimStart().length
  const all = [
    ...files,
    ...(attached ?? []).map((a) => {
      const at = Math.min((a.offset ?? 0) - lead, typed.trim().length)
      return { ...a, offset: start + Math.max(at, 0) }
    }),
  ]
  const own = withOwnNames([
    ...all.filter((a) => a.attachmentId),
    ...all.filter((a) => !a.attachmentId),
  ])
  return all.map((a) => own.find(({ id }) => id === a.id) ?? a)
}

/**
 * What the composer lacks by now of `copy`, a message put back earlier: its
 * words, unless they still stand there with anything written around them,
 * and the files that were taken out. `null` when it is all there.
 */
export function missingFromComposer<
  Row extends QueuedRow & { attachments: Attachment[] },
>(
  copy: Row,
  typed: string,
  attached: readonly Pick<Attachment, 'id'>[],
): Row | null {
  const text = copy.text.trim()
  const around = typed.split(text)
  const there =
    text === '' ||
    around
      .slice(1)
      .some(
        (after, i) =>
          !/[\p{L}\p{N}]$/u.test(around[i]) && !/^[\p{L}\p{N}]/u.test(after),
      )
  const files = copy.attachments.filter(
    (a) => !attached.some((b) => b.id === a.id),
  )
  if (there && files.length === 0) return null
  return {
    ...copy,
    text: there ? '' : copy.text,
    // A place in words that stand elsewhere now says nothing.
    attachments: there ? files.map((a) => ({ ...a, offset: 0 })) : files,
  }
}

/** The notice that says where the pulled-back messages went. */
export function pulledBackNotice(count: number): string {
  return count === 1
    ? 'Your queued message was not sent. It is back in the composer.'
    : `Your ${count} queued messages were not sent. They are back in the composer.`
}

/** The notice for messages nobody can tell the place of (`unsure`). */
export function unsureNotice(count: number): string {
  return count === 1
    ? 'could not tell whether your queued message was taken back — it is in the composer. Look in the chat before you send it again.'
    : `could not tell whether your ${count} queued messages were taken back — they are in the composer. Look in the chat before you send them again.`
}

/** The notice for a Stop that went out although the queue could not be held. */
export const QUEUE_NOT_HELD =
  'could not pause your queued messages — one that still waited stands in the chat without an answer.'
/** The notice for a Stop that could not read the queue before it went out. */
export const QUEUE_NOT_CHECKED =
  'could not check for queued messages — one that still waited stands in the chat without an answer.'
