import type { RowActivity } from '@/lib/chat-row-activity'
import { rowActivityLabel } from '@/lib/chat-row-activity'
import { normalizeProjectPath } from '@/lib/conversation-groups'
import type { NeedsYou } from '@/lib/needs-you'
import type { Conversation } from '@/types/chat'

/** Amber is only ever "a person is needed"; red a failure; green unread news. */
export type RowTone = 'attention' | 'alert' | 'ok' | 'quiet'
export type RowGlyph = 'hand' | 'alert' | 'check' | 'eye' | 'stop' | 'spinner'

/** What a chat's second line leads with. Without `text`, the line says where
 *  the chat runs instead. */
export interface RowState {
  tone: RowTone
  glyph: RowGlyph | null
  text: string | null
}

const quiet = (
  glyph: RowGlyph | null = null,
  text: string | null = null,
): RowState => ({ tone: 'quiet', glyph, text })

/**
 * The state in words. A chat at work shows the spinner over its place, not
 * the step it is on: thinking and running functions take turns every few
 * seconds, and a list that rewrites its lines as fast can't be read. The
 * steps that hold (a stop, a compaction, calls that don't come back) are
 * named.
 */
export function rowState(
  activity: RowActivity,
  conversation: Pick<Conversation, 'statusReason' | 'waitingOn'>,
  asked?: NeedsYou,
): RowState {
  if (asked) return { tone: 'attention', glyph: 'hand', text: asked.text }
  const words = rowActivityLabel(activity, conversation)
  switch (activity) {
    case 'question':
      return { tone: 'attention', glyph: 'hand', text: words }
    case 'error':
      return { tone: 'alert', glyph: 'alert', text: words }
    case 'finished':
      return { tone: 'ok', glyph: 'check', text: words }
    case 'observer':
      return quiet('eye', words)
    case 'stopped':
      return quiet('stop', words)
    case 'idle':
    case 'inactive':
      return quiet()
    case 'pending':
    case 'compacting':
    case 'stopping':
      return quiet('spinner', words)
    case 'thinking':
    case 'functions':
    case 'preparing':
      return quiet('spinner')
  }
}

export interface RowPlace {
  /** The folder's own name. */
  folder: string | null
  /** The branch it was on at the chat's last turn. */
  branch: string | null
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null

/**
 * Where a chat runs. The harness keeps the branch of its folder in the
 * session's metadata (`git`), read at each turn; one that was read in
 * another folder is not this one's (the chat moved since, or was forked).
 */
export function rowPlace(
  conversation: Pick<Conversation, 'workingDir' | 'sessionMetadata'>,
): RowPlace {
  const path = normalizeProjectPath(conversation.workingDir)
  if (!path) return { folder: null, branch: null }
  const git = conversation.sessionMetadata?.git
  const branch =
    isRecord(git) &&
    typeof git.folder === 'string' &&
    normalizeProjectPath(git.folder) === path &&
    typeof git.branch === 'string' &&
    git.branch
      ? git.branch
      : null
  return { folder: path.split('/').pop() || path, branch }
}
