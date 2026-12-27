/**
 * How much of an account's limits is used (`harness::accounts::list`): one
 * shape for every harness that has accounts, and which account a chat runs on.
 */
import {
  CLAUDE_CODE_PROVIDER,
  FOLLOW_GLOBAL,
} from '@/lib/backend/claude-accounts'
import { parseProjectAccount } from '@/lib/backend/projects'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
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

/** The accounts one or more harnesses share (`claude-code`, `codex`). */
interface AccountFamily {
  id: string
  /** The harnesses and providers on these accounts. */
  runs: string[]
  /** Null while there is none, or nobody can say. */
  default: string | null
  accounts: { id: string; usage: AccountUsage | null }[]
}

/** What decides the account a chat runs on. */
export interface ChatRunsOn {
  harness: string
  /** The provider of its next turn; null while nobody knows it. */
  provider: string | null
  /** Its Claude Code account; absent until it is known. */
  claudeAccount?: string
  /** The chat's own choice for each other family (`metadata.accounts`). */
  chatAccounts?: unknown
  /** Its project's (`accounts`); null for none, absent until it is read. */
  projectAccounts?: unknown
}

const under = (value: unknown, key: string): unknown =>
  value && typeof value === 'object'
    ? (value as Record<string, unknown>)[key]
    : undefined

/** iii's own loop runs on its model's provider, another harness on itself. */
function familyOf(
  families: readonly AccountFamily[],
  { harness, provider }: ChatRunsOn,
): AccountFamily | undefined {
  if (harness !== DEFAULT_HARNESS_ID)
    return families.find(({ runs }) => runs.includes(harness))
  if (!provider) return undefined
  return families.find(({ id, runs }) =>
    id === CLAUDE_CODE_PROVIDER
      ? provider === CLAUDE_CODE_PROVIDER
      : runs.includes(provider),
  )
}

/**
 * The account of `family` the harness runs the chat on (`resolve_turn` and
 * `resolve_owned` in harness/src/accounts.rs); nothing while that isn't known.
 */
function accountOf(
  family: AccountFamily,
  { harness, claudeAccount, chatAccounts, projectAccounts }: ChatRunsOn,
): string | null | undefined {
  if (family.id === CLAUDE_CODE_PROVIDER) return claudeAccount
  // iii's own loop names an account for Claude Code alone.
  if (harness === DEFAULT_HARNESS_ID) return family.default
  const own = under(chatAccounts, family.id)
  const choice = typeof own === 'string' ? own.trim() : ''
  if (choice) return choice === FOLLOW_GLOBAL ? family.default : choice
  if (projectAccounts === undefined) return undefined
  const pin = parseProjectAccount(under(projectAccounts, family.id))
  return pin.mode === 'pinned' ? pin.account_id : family.default
}

/**
 * The usage of the account the chat runs on; null when it has none, when
 * nobody has read any, and while its account isn't known: never another one's.
 */
export async function readChatUsage(
  chat: ChatRunsOn,
): Promise<AccountUsage | null> {
  const client = await getIiiClient()
  const { harnesses } = await client.call<{ harnesses: AccountFamily[] }>(
    ACCOUNTS_LIST_FUNCTION_ID,
    {},
    { timeoutMs: READ_TIMEOUT_MS },
  )
  const family = familyOf(harnesses, chat)
  const account = family && accountOf(family, chat)
  return family?.accounts.find(({ id }) => id === account)?.usage ?? null
}
