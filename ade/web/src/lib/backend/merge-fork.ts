/**
 * `harness::merge-fork`: what a fork added goes back to the chat it was
 * forked from, as one entry its next turn reads. No turn starts.
 *
 * Refusals arrive as one JSON object with `code: "merge_refused"`, a `reason`
 * and a `message` that is ready for the screen.
 */
import { errText } from '@/lib/errors'
import { conversationHarnessId, DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'
import type { Conversation } from '@/types/chat'
import { parseProjectError } from './projects'

export const MERGE_FORK_FUNCTION = 'harness::merge-fork'

export interface MergedFork {
  /** The chat it was merged into. */
  session_id: string
  entry_id: string
  /** The messages and replies the fork had added. */
  messages: number
  /** Items left out of the text for size. */
  omitted: number
}

/**
 * The chat `conversation` was forked from, when it can be merged back. A side
 * chat is a fork too, but goes back through its summary.
 */
export function forkSourceId(conversation: Conversation): string | null {
  if (conversation.sessionMetadata?.side_chat_of) return null
  return conversation.forkedFrom ?? null
}

/**
 * Whether `source` could ever take a fork's text: another harness's agent
 * keeps the chat itself and would not read it. What passes (a running turn, an
 * archived chat) is left to the harness, which says what to do about it.
 */
export function takesMerge(source: Conversation): boolean {
  return (
    conversationHarnessId(source) === DEFAULT_HARNESS_ID &&
    source.sessionMetadata?.read_only !== true
  )
}

/** Merges the fork; a refusal rejects with the harness's own sentence. */
export async function mergeFork(sessionId: string): Promise<MergedFork> {
  const client = await getIiiClient()
  try {
    return await client.call<MergedFork>(MERGE_FORK_FUNCTION, {
      session_id: sessionId,
    })
  } catch (error) {
    throw new Error(parseProjectError(error)?.message ?? errText(error))
  }
}
