import { useEffect, useState } from 'react'
import {
  ACCOUNTS_CHANGED_FUNCTION_ID,
  type AccountUsage,
  type ChatRunsOn,
  readChatUsage,
} from '@/lib/backend/account-usage'
import { conversationHarnessId } from '@/lib/harnesses'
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

/** What only the chat's own view knows of the account it runs on. */
export type LimitsRunOn = Pick<
  ChatRunsOn,
  'provider' | 'claudeAccount' | 'projectAccounts'
>

/**
 * Runs `read` now and after each call of one of `events`, while `key` is
 * set; the answer is the newest read's, belongs to that key and is null for
 * another.
 */
function useFollowed<T>(
  key: string | null,
  events: readonly { id: string; filters?: Record<string, unknown> }[],
  read: () => Promise<T | null>,
): T | null {
  const [answer, setAnswer] = useState<{ key: string; value: T | null }>()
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
    return () => {
      over = true
      clearTimeout(settle)
      for (const off of offs) off()
    }
  }, [key])
  return answer?.key === key ? answer.value : null
}

/** The limits of the account a chat runs on; read only while `enabled`. */
export function useChatLimits(
  conversation: Pick<
    Conversation,
    'id' | 'harness' | 'status' | 'sessionMetadata'
  >,
  runsOn: LimitsRunOn,
  enabled: boolean,
): ChatLimits {
  const { id, status, sessionMetadata } = conversation
  const chat: ChatRunsOn = {
    harness: conversationHarnessId(conversation),
    chatAccounts: sessionMetadata?.accounts,
    ...runsOn,
  }
  const usage = useFollowed(
    enabled ? JSON.stringify(chat) : null,
    [{ id: ACCOUNTS_CHANGED_FUNCTION_ID }],
    () => readChatUsage(chat),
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
  return { usage, wait }
}
