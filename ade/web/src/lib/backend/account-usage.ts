/**
 * How much of an account's limits is used (`harness::accounts::*`): one shape
 * for every harness that has accounts.
 */
import { getIiiClient } from '@/lib/iii-client'

export const USAGE_READ_FUNCTION_ID = 'harness::accounts::usage::read'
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

/**
 * The usage of `account` in the account family `harness`, or of the account
 * the family runs on by default when the chat doesn't say; null when nobody
 * has read any, never another account's.
 */
export async function readAccountUsage(
  harness: string,
  account?: string,
): Promise<AccountUsage | null> {
  const client = await getIiiClient()
  const { harnesses } = await client.call<{
    harnesses: {
      id: string
      accounts: { id: string; usage: AccountUsage | null }[]
    }[]
  }>(
    USAGE_READ_FUNCTION_ID,
    { harness, ...(account ? { account } : {}) },
    { timeoutMs: READ_TIMEOUT_MS },
  )
  const accounts = harnesses.find(({ id }) => id === harness)?.accounts ?? []
  if (!account && accounts.length === 1) return accounts[0]?.usage ?? null
  let id = account
  if (!id && accounts.length > 1) {
    const list = await client.call<{
      harnesses: { id: string; default: string }[]
    }>(ACCOUNTS_LIST_FUNCTION_ID, { harness }, { timeoutMs: READ_TIMEOUT_MS })
    id = list.harnesses.find((family) => family.id === harness)?.default
  }
  return accounts.find((row) => row.id === id)?.usage ?? null
}
