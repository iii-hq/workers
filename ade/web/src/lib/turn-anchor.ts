import { belongsToEntry } from '@/lib/sessions/entry-mapper'
import type { Message } from '@/types/chat'

/** One text of an entry. Its id counts from the entry's start and can be another
 *  text's once the chat is read again; its words stay. */
export interface EntryText {
  id: string
  content: string
}

/**
 * The transcript row one entry lands on: the entry's first row, else the
 * call row its `function_result` was folded into. A result has no row of
 * its own, and what `harness::context-items` lists from a call (a fetched
 * page, a created pull request, a file a function wrote) names the result.
 * Null when no loaded row holds it. `text` picks one of the entry's rows.
 */
export function entryAnchorMessageId(
  messages: ReadonlyArray<Message>,
  entryId: string,
  text?: EntryText,
): string | null {
  if (!entryId) return null
  if (text) {
    const same = messages.filter(
      (m) =>
        m.role === 'assistant' &&
        belongsToEntry(m.id, entryId) &&
        m.content === text.content,
    )
    const meant = same.find((m) => m.id === text.id) ?? same[0]
    if (meant) return meant.id
  }
  const own = messages.find((m) => belongsToEntry(m.id, entryId))
  if (own) return own.id
  const call = messages.find(
    (m) => m.role === 'function-call' && m.resultEntryId === entryId,
  )
  return call?.id ?? null
}

/**
 * The transcript row a trace's "go to message" should land on, for one
 * harness turn.
 *
 * Harness-derived entry ids embed the turn id — `e_<turn_id>_<step>_assistant`,
 * `e_<turn_id>_<function_call_id>`, `e_<turn_id>_stopped` (harness/src/ids.rs)
 * — so the turn's rows are found by prefix. The USER row that started the
 * turn (`e_idem_<message_id>` / `e_q_<id>`) does not carry the turn id; it is
 * recovered positionally as the nearest user row directly above the turn's
 * first entry, which reads better as a landing point than an arbitrary function
 * call. The backward walk skips local-only rows (uid-based system notices)
 * and rows that start no exchange ({@link startsNoExchange}), but stops at
 * any other durable entry — a user row beyond one belongs to a different
 * exchange.
 *
 * Returns null when the transcript holds no entry of that turn (e.g. a turn
 * still streaming on optimistic local ids, or a pruned history).
 */
export function turnAnchorMessageId(
  messages: ReadonlyArray<Message>,
  turnId: string,
): string | null {
  if (!turnId) return null
  const prefix = `e_${turnId}_`
  const first = messages.findIndex((m) => m.id.startsWith(prefix))
  if (first === -1) return null
  for (let i = first - 1; i >= 0; i--) {
    const m = messages[i]
    if (startsNoExchange(m)) continue
    if (m.role === 'user') return m.id
    if (m.id.startsWith('e_')) break
  }
  return messages[first].id
}

/**
 * A row that can sit between a turn's user row and its first entry without
 * starting an exchange: a `/compact` the person sent while the turn's first
 * step generated, and a compaction's own rows (`e_cmp_…`: its start notice,
 * its marker or the notice it ends with).
 */
function startsNoExchange(m: Message): boolean {
  return (m.role === 'user' && m.command === true) || m.id.startsWith('e_cmp_')
}

/**
 * The one entry every harness turn that generated anything wrote first: its
 * first generate step, `e_<turn_id>_0_assistant`. Steps count from 0: the
 * harness creates a turn record at `step: 0` and names the assistant entry
 * after the step that produced it (harness/src/functions/send.rs,
 * harness/src/turn_loop.rs `ids::assistant_entry_id(turn_id, payload.step)`).
 * A paged transcript uses it as the `until_entry_id` anchor to widen the
 * loaded window back to a turn the reader was linked to but which is not
 * loaded yet. The user row above it may still be on the page before;
 * `turnAnchorMessageId` then lands on this entry instead.
 */
export function turnFirstEntryId(turnId: string): string {
  return `e_${turnId}_0_assistant`
}
