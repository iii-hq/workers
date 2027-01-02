/**
 * The suggested next prompt (`harness::next-prompt`): what the person might
 * write after a reply, predicted by the router's small model.
 *
 * The harness asks once per reply and gives every client the same answer. A
 * page asks only for a chat somebody looks at, once per reply too, and a chat
 * without a suggestion looks as it always did: no error is ever shown.
 */
import { getIiiClient } from '@/lib/iii-client'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import type { AssistantMessage, Conversation } from '@/types/chat'

export const NEXT_PROMPT_FUNCTION_ID = 'harness::next-prompt'
/** Outwaits the harness, which waits for the router. */
const TIMEOUT_MS = 130_000
/** The harness has none for an older reply. */
const FRESH_MS = 60 * 60 * 1_000

export const NEXT_PROMPT_TITLE = 'Suggest the next prompt'
export const NEXT_PROMPT_DESCRIPTION =
  'After a reply, an open chat shows what you might write next; Tab takes it. For that the end of the chat goes to a small model, whose provider can be another one than the chat’s.'

/** Whether it is on; null on a harness that has none, whose switch hides. */
export function parseNextPromptSetting(
  settings: Record<string, unknown> | null | undefined,
): boolean | null {
  const raw = settings?.next_prompt
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  return (raw as Record<string, unknown>).enabled === true
}

/** The finished reply at the end of the chat that a next prompt would follow. */
export function replyToFollow({
  messages,
}: Pick<Conversation, 'messages'>): AssistantMessage | null {
  const last = messages.at(-1)
  return last?.role === 'assistant' && !last.streaming && last.content.trim()
    ? last
    : null
}

export function isFreshReply(createdAt: number): boolean {
  return Date.now() - createdAt < FRESH_MS
}

const asked = new Map<string, Promise<string | null>>()

/** The suggestion after `replyId`, asked for once by all of this page's views. */
export function nextPromptAfter(
  sessionId: string,
  replyId: string,
): Promise<string | null> {
  const key = `${sessionId}\n${replyId}`
  const known = asked.get(key)
  if (known) return known
  const answer = ask(sessionId, entryIdOfMessage(replyId))
    .catch(() => ({ settled: false, text: null }))
    .then(({ settled, text }) => {
      // Asked again when the chat is looked at the next time.
      if (!settled) asked.delete(key)
      return text
    })
  asked.set(key, answer)
  return answer
}

/** `settled` is false when the harness could not say: no model right now, or
    the chat has gone on and its answer follows another reply than `entryId`. */
async function ask(
  sessionId: string,
  entryId: string,
): Promise<{ settled: boolean; text: string | null }> {
  const client = await getIiiClient()
  const answer = await client.call<{
    entry_id?: unknown
    suggestion?: unknown
  } | null>(
    NEXT_PROMPT_FUNCTION_ID,
    { session_id: sessionId },
    { timeoutMs: TIMEOUT_MS },
  )
  if (answer?.entry_id !== entryId) return { settled: false, text: null }
  const text = answer.suggestion
  return {
    settled: true,
    text: typeof text === 'string' && text.trim() ? text : null,
  }
}

/* ── dismissed with Escape, or used ─────────────────────────────────── */

const dismissed = new Set<string>()
const listeners = new Set<() => void>()

export function dismissNextPrompt(replyId: string): void {
  dismissed.add(replyId)
  for (const listener of listeners) listener()
}

export function isNextPromptDismissed(replyId: string): boolean {
  return dismissed.has(replyId)
}

export function onNextPromptDismissed(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}
