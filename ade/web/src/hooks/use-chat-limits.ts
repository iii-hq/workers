import { useEffect, useRef, useState } from 'react'
import {
  ACCOUNTS_CHANGED_FUNCTION_ID,
  type AccountUsage,
  readChatUsage,
} from '@/lib/backend/account-usage'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'
import type { Conversation } from '@/types/chat'

/** Folds a burst of changes into one read. */
const SETTLE_MS = 300

/** The chat goes on by itself once its limit allows it (`harness::status`). */
export interface LimitWait {
  until_ms: number
  /** The provider named that time; else the chat just tries again then. */
  provider_named: boolean
}

export interface ChatLimits {
  usage: AccountUsage | null
  wait: LimitWait | null
}

/**
 * Runs `read` now, after each call of one of `events` and when `again`
 * changes, while `key` is set; the answer is the newest read's, belongs to
 * that key and is null for another.
 */
function useFollowed<T>(
  key: string | null,
  events: readonly { id: string; filters?: Record<string, unknown> }[],
  read: () => Promise<T | null>,
  again?: string,
): T | null {
  const [answer, setAnswer] = useState<{ key: string; value: T | null }>()
  const reread = useRef<(() => void) | null>(null)
  const seen = useRef(again)
  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` stands for what is read
  useEffect(() => {
    if (key === null) return
    let over = false
    let settle: ReturnType<typeof setTimeout> | undefined
    const offs: (() => void)[] = []
    let newest = 0
    const now = async () => {
      newest += 1
      const mine = newest
      // One that failed says nothing, and what was read before may be over.
      const value = await read().catch(() => null)
      if (!over && mine === newest) setAnswer({ key, value })
    }
    for (const { id, filters } of events)
      subscribeObserved(
        id,
        filters ? { filters } : {},
        () => {
          clearTimeout(settle)
          settle = setTimeout(() => void now(), SETTLE_MS)
        },
        { handler: 'iii::console::chat-limits' },
      )
        .then((off) => {
          if (over) off()
          else offs.push(off)
        })
        .catch(() => {})
    void now()
    reread.current = () => void now()
    return () => {
      over = true
      reread.current = null
      clearTimeout(settle)
      for (const off of offs) off()
      // Nobody follows it any more, so it may be over when somebody looks again.
      setAnswer(undefined)
    }
  }, [key])
  useEffect(() => {
    if (seen.current === again) return
    seen.current = again
    reread.current?.()
  }, [again])
  return answer?.key === key ? answer.value : null
}

/** The longest a timer can wait; a longer wait is looked at again by then. */
const TIMER_MOST_MS = 2 ** 31 - 1

/** `wait` until its time has come. */
function useUntilOver(wait: LimitWait | null): LimitWait | null {
  const until = wait?.until_ms
  const [over, setOver] = useState<number>()
  useEffect(() => {
    if (until === undefined) return
    let timer: ReturnType<typeof setTimeout>
    const look = () => {
      const left = until - Date.now()
      if (left <= 0) setOver(until)
      else timer = setTimeout(look, Math.min(left, TIMER_MOST_MS))
    }
    look()
    return () => clearTimeout(timer)
  }, [until])
  return until === over ? null : wait
}

/** The limits of the account a chat runs on; read only while `enabled`. */
export function useChatLimits(
  conversation: Pick<
    Conversation,
    | 'id'
    | 'harness'
    | 'model'
    | 'projectId'
    | 'sessionMetadata'
    | 'serverMetaUpdatedAt'
    | 'status'
  >,
  enabled: boolean,
): ChatLimits {
  const { id, harness, model, projectId, sessionMetadata, status } =
    conversation
  // Any of these can move the chat to another account, with no event of the
  // accounts: the number of the one before is gone at once.
  const { claude_account, accounts } = sessionMetadata ?? {}
  const place = [id, harness, model, projectId, claude_account, accounts]
  const usage = useFollowed(
    enabled ? JSON.stringify(place) : null,
    [{ id: ACCOUNTS_CHANGED_FUNCTION_ID }],
    () => readChatUsage(id),
    // The harness goes by what is stored, a moment after it changed here, and
    // knows a new chat from its first turn on.
    `${status} ${conversation.serverMetaUpdatedAt}`,
  )
  const wait = useFollowed(
    enabled && status !== 'working' ? `${id} ${status}` : null,
    [
      {
        id: 'harness::limits::on-changed',
        filters: { 'input.session_id': { $eq: id } },
      },
    ],
    async () => {
      const client = await getIiiClient()
      const answer = await client.call<{
        waiting_for_limit?: LimitWait
      } | null>('harness::status', { session_id: id })
      const wait = answer?.waiting_for_limit
      // In the past, something else holds the chat.
      return wait && wait.until_ms > Date.now() ? wait : null
    },
  )
  return { usage, wait: useUntilOver(wait) }
}
