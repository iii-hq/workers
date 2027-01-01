import type { RowActivity } from '@/lib/chat-row-activity'
import type { Conversation } from '@/types/chat'

/**
 * What a chat row says in words, where its age stands at rest. Coarser than
 * `RowActivity`: one word per thing the reader can do about it.
 */
export type RowStatus =
  | 'working'
  /** On an observer, a sub-agent, a call or a limit that comes back: nothing
   *  for the reader to do. */
  | 'waiting'
  | 'approval'
  | 'input'
  | 'form'
  /** It waits for something only the reader can do, somewhere else. */
  | 'action'
  /** At its usage limit; `failed` when the engine does not say the code. */
  | 'limited'
  | 'failed'
  /** Finished, not read yet. */
  | 'done'

export const ROW_STATUS_WORDS: Readonly<Record<RowStatus, string>> = {
  working: 'Working',
  waiting: 'Waiting',
  approval: 'Approval',
  input: 'Input',
  form: 'Private form',
  action: 'Needs you',
  limited: 'Limited',
  failed: 'Failed',
  done: 'Done',
}

const STATUS_OF_ACTIVITY: Readonly<Record<RowActivity, RowStatus | null>> = {
  thinking: 'working',
  functions: 'working',
  preparing: 'working',
  compacting: 'working',
  stopping: 'working',
  pending: 'waiting',
  observer: 'waiting',
  'limit-wait': 'waiting',
  approval: 'approval',
  question: 'input',
  form: 'form',
  action: 'action',
  limited: 'limited',
  error: 'failed',
  finished: 'done',
  stopped: null,
  inactive: null,
  idle: null,
}

/** The row's status, or `null` at rest, where the row shows its age. */
export function rowStatus(activity: RowActivity): RowStatus | null {
  return STATUS_OF_ACTIVITY[activity]
}

/**
 * When the work or the wait the row names began, for its minutes.
 * `undefined` when this tab did not hear it begin, and for a status that
 * counts no minutes.
 */
export function rowStatusSince(
  activity: RowActivity,
  conversation: Pick<Conversation, 'status' | 'statusReason' | 'statusSince'>,
): number | undefined {
  const status = rowStatus(activity)
  if (status !== 'working' && status !== 'waiting') return undefined
  const heard = conversation.statusSince
  // A status set any other way (a send's own mark, a list read) is newer.
  if (!heard || heard.status !== conversation.status) return undefined
  if (activity !== 'pending') return heard.since
  // Parked within a turn: the wait began with the phase, not with the turn.
  return heard.reason === conversation.statusReason
    ? heard.reasonSince
    : undefined
}

/** The status for a screen reader: the row's word, then what it is about. */
export function spokenRowStatus(status: RowStatus, detail: string): string {
  const word = ROW_STATUS_WORDS[status].toLowerCase()
  const about = detail.toLowerCase()
  return about.includes(word) ? about : `${word}: ${about}`
}
