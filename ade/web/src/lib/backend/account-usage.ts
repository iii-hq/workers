/**
 * How much of its account's limits a chat has used (`harness::accounts::list`):
 * one shape for every harness that has accounts. Which account that is, the
 * harness says.
 */
import { getIiiClient } from '@/lib/iii-client'

export const ACCOUNTS_LIST_FUNCTION_ID = 'harness::accounts::list'
export const ACCOUNTS_CHANGED_FUNCTION_ID = 'harness::accounts::on-changed'
const READ_TIMEOUT_MS = 20_000

export interface UsageWindow {
  kind: 'five_hour' | 'week'
  /** A week of one model alone. */
  model?: string
  group?: { id: string; name: string }
  used_percent: number
  /** Null: no window is running. */
  resets_at_ms: number | null
  /** It began again after this reading. */
  reset_since_read?: boolean
}

export interface AccountUsage {
  as_of_ms: number
  windows: UsageWindow[]
  /** The latest reading failed; the windows are the last good ones. */
  error?: { code: string; message: string }
}

interface AccountsAnswer {
  harnesses: {
    id: string
    accounts: { id: string; usage: AccountUsage | null }[]
  }[]
  /** Null: on no account, or nobody can say now. Absent: an older harness. */
  chat?: { family: string; account_id: string } | null
}

/** The usage of the account the chat runs on, never another one's. */
export async function readChatUsage(
  session_id: string,
): Promise<AccountUsage | null> {
  const client = await getIiiClient()
  const { harnesses, chat } = await client.call<AccountsAnswer>(
    ACCOUNTS_LIST_FUNCTION_ID,
    { session_id },
    { timeoutMs: READ_TIMEOUT_MS },
  )
  if (!chat) return null
  const family = harnesses.find(({ id }) => id === chat.family)
  return (
    family?.accounts.find(({ id }) => id === chat.account_id)?.usage ?? null
  )
}
