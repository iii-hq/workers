import { useEffect, useState } from 'react'
import {
  ACCOUNTS_CHANGED_FUNCTION_ID,
  type AccountUsage,
  readAccountUsage,
} from '@/lib/backend/account-usage'
import { conversationHarnessId, DEFAULT_HARNESS_ID } from '@/lib/harnesses'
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
 * The account family a chat runs on: its harness, or for iii's own loop the
 * provider of its model. One without accounts (an API key) has no reading.
 */
function familyOf({
  harness,
  model,
}: Pick<Conversation, 'harness' | 'model'>): string | null {
  const id = conversationHarnessId({ harness })
  if (id !== DEFAULT_HARNESS_ID) return id
  const [provider, rest] = model?.split('::') ?? []
  return (rest && provider) || null
}

/**
 * Runs `read` now and after each call of one of `events`, while `key` is
 * set; the answer belongs to that key and is null for another.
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
    const now = () =>
      read().then(
        (value) => {
          if (!over) setAnswer({ key, value })
        },
        // One that failed leaves the last answer, which says how old it is.
        () => {},
      )
    for (const { id, filters } of events)
      subscribeObserved(
        id,
        filters ? { filters } : {},
        () => {
          clearTimeout(settle)
          settle = setTimeout(now, SETTLE_MS)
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
  conversation: Pick<Conversation, 'id' | 'harness' | 'model' | 'status'>,
  /** The account it runs on, where that is known. */
  account: string | undefined,
  enabled: boolean,
): ChatLimits {
  const { id, status } = conversation
  const family = familyOf(conversation)
  const usage = useFollowed(
    enabled && family ? JSON.stringify([family, account]) : null,
    [{ id: ACCOUNTS_CHANGED_FUNCTION_ID }],
    () => readAccountUsage(family ?? '', account),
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
