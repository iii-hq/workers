import { useMemo } from 'react'
import { getDefaultBackend } from '@/lib/backend'
import { useClaudeAccounts } from '@/lib/backend/claude-accounts'
import type { ProviderListEntry } from '@/lib/models-catalog'
import {
  buildProviderAccounts,
  type ProviderAccounts,
  useConnectedAccounts,
  useScopedProviderAccounts,
} from '@/lib/provider-accounts'

/**
 * The accounts a surface shows next to its models. `claudeAccountId` is the
 * Claude Code account the chat resolved (its pin, project or the global
 * one); without it the global account stands in.
 */
export function useProviderAccountsValue(
  providers: readonly ProviderListEntry[],
  claudeAccountId?: string | null,
): ProviderAccounts {
  const realBackend = getDefaultBackend().id === 'real'
  const claude = useClaudeAccounts(realBackend)
  const { codex, keyHints, claudeSignIn, copilot, antigravity } =
    useConnectedAccounts(realBackend ? providers : [])
  const snapshot = claude.gate === 'full' ? claude.claude : null
  const id = claudeAccountId ?? snapshot?.global ?? null
  const account = id ? claude.account(id) : null
  const count = snapshot?.accounts.length ?? 0
  return useMemo(
    () =>
      buildProviderAccounts({
        claude: {
          account: account
            ? {
                id: account.id,
                name: account.name,
                color: account.color,
                email: account.email,
                plan: account.plan,
              }
            : null,
          count,
        },
        codex,
        keyHints,
        // Claude Code's own sign-in names the account only when no accounts
        // worker resolved one: a chat pinned to an account that is gone
        // runs on no other identity, so it names none.
        claudeSignIn: id ? null : claudeSignIn,
        copilot,
        antigravity,
      }),
    [account, id, count, codex, keyHints, claudeSignIn, copilot, antigravity],
  )
}

/**
 * The accounts a model surface shows: the ones a parent provided (a chat
 * names its own Claude Code account), else the global ones read here.
 */
export function useModelAccounts(
  providers: readonly ProviderListEntry[],
): ProviderAccounts {
  const scoped = useScopedProviderAccounts()
  const own = useProviderAccountsValue(scoped ? NO_PROVIDERS : providers)
  return scoped ?? own
}

const NO_PROVIDERS: readonly ProviderListEntry[] = []
