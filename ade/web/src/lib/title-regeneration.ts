/**
 * "Regenerate title": the harness writes a chat's title again
 * (`harness::regenerate-title`). The chat's metadata says while a title is
 * being written, in every open client; only the one that asked hears how it
 * went. The words are T3 Code's.
 */
import { errorCode } from '@iii-dev/console-ui/format'
import { useEffect, useState, useSyncExternalStore } from 'react'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import type { Conversation } from '@/types/chat'

export const REGENERATE_TITLE_FUNCTION_ID = 'harness::regenerate-title'
/** `router::title` answers within 100 seconds. */
const TIMEOUT_MS = 120_000

export interface TitleNotice {
  seq: number
  text: string
}

let asked: ReadonlySet<string> = new Set()
let notice: TitleNotice | null = null
let seq = 0
const listeners = new Set<() => void>()

function emit(): void {
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

function say(text: string): void {
  seq += 1
  notice = { seq, text }
}

/** The harness's own sentence, without the code before it. */
function why(error: unknown): string {
  const text = errText(error)
  const code = errorCode(error)
  return code && text.startsWith(`${code}: `)
    ? text.slice(code.length + 2)
    : text
}

export async function regenerateTitle(id: string): Promise<void> {
  if (asked.has(id)) return
  asked = new Set([...asked, id])
  emit()
  try {
    const client = await getIiiClient()
    const { status } = await client.call<{ status: string }>(
      REGENERATE_TITLE_FUNCTION_ID,
      { session_id: id },
      { timeoutMs: TIMEOUT_MS },
    )
    // A new title shows by itself, and so does a rename that came first.
    if (status === 'unchanged')
      say('Title kept. The current title already fits this chat.')
  } catch (error) {
    say(`Failed to regenerate the title. ${why(error)}`)
  } finally {
    asked = new Set([...asked].filter((other) => other !== id))
    emit()
  }
}

export function dismissTitleNotice(): void {
  notice = null
  emit()
}

export function useTitleNotice(): TitleNotice | null {
  return useSyncExternalStore(
    subscribe,
    () => notice,
    () => null,
  )
}

/** Whether a title is being written for the chat, its first one included. */
export function useTitleWriting(
  conversation: Pick<Conversation, 'id' | 'sessionMetadata'>,
): boolean {
  const waiting = useSyncExternalStore(
    subscribe,
    () => asked.has(conversation.id),
    () => false,
  )
  const at = conversation.sessionMetadata?.title_writing_at_ms
  const since = typeof at === 'number' ? at : null
  // A harness that stopped leaves its mark behind.
  const [expired, setExpired] = useState(() =>
    since !== null && Date.now() - since >= TIMEOUT_MS ? since : null,
  )
  useEffect(() => {
    if (since === null) return
    const left = Math.min(TIMEOUT_MS, since + TIMEOUT_MS - Date.now())
    const timer = setTimeout(() => setExpired(since), Math.max(0, left))
    return () => clearTimeout(timer)
  }, [since])
  return waiting || (since !== null && since !== expired)
}
