/**
 * The account each provider is connected with, for every place a model shows
 * (the picker's rows and trigger, the reply header, Details):
 *
 * - `claude-code`: the Claude Code account this chat runs on (its own pin,
 *   its project's, or the global one), named and coloured as in Settings.
 *   It is the one provider with several accounts.
 * - `openai-codex`: the ChatGPT account the worker signed in with.
 * - `github-copilot`: the GitHub user the worker signed in with.
 * - `antigravity`: how agy signed in (agy's token is never read, so there
 *   is no email).
 * - API key providers: the stored key, by its masked hint.
 *
 * ChatView provides the chat's own resolution; everywhere else (Manage
 * models, a profile's model field) reads the global Claude Code account.
 */
import {
  createContext,
  type ReactNode,
  useContext,
  useEffect,
  useState,
} from 'react'
import { getIiiClient } from '@/lib/iii-client'
import type { ProviderListEntry } from '@/lib/models-catalog'
import {
  type ConnectionKind,
  connectionKindOf,
} from '@/lib/provider-connection'
import { getSecret, secretRefName } from '@/lib/secrets'

export interface ProviderAccount {
  /** What a row shows: the account's name, a short id or a key hint. */
  label: string
  /** The label is a personal detail (`email`, `username`, `account ID`), so a
   *  row covers it (`PrivateText`). */
  personal?: string
  /** The account in words, for a tooltip: never a personal detail, which a
   *  tooltip would show to whoever is watching. */
  title: string
  /** A Claude Code account's colour (`blue`, `green`, …). */
  color?: string
  /** The provider has more than one account: rows name the one in use. */
  multiple: boolean
  /** A Claude Code account's id (its usage limits are read by it). */
  id?: string
  /** A second line for the details popover: the full id. */
  detail?: string
  /** The account's email, when the provider tells it. */
  email?: string
  /** How it signed in, in words: `ChatGPT Pro account`, `API key`. */
  method?: string
  /** The organization the account belongs to (a Claude Team's name). */
  organization?: string
  /** The account's username on the provider (a GitHub login). */
  username?: string
  /** How this sign-in pays, when it differs from the provider's usual
   *  (Antigravity on a Gemini API key bills that key). */
  kind?: ConnectionKind
}

/** GitHub Copilot's sign-in (`provider::github-copilot::auth::status`). */
export interface CopilotSignIn {
  login: string | null
  email: string | null
  plan: string | null
}

/** How agy signed in (`provider::antigravity::status`). */
export interface AntigravitySignIn {
  method: 'google' | 'gemini-key' | 'adc'
}

const ANTIGRAVITY_METHOD: Record<AntigravitySignIn['method'], string> = {
  google: 'Google account',
  'gemini-key': 'Gemini API key',
  adc: 'Google Cloud credentials',
}

/** Claude Code's own sign-in (`provider::claude-code::auth::status`). */
export interface ClaudeSignIn {
  email: string | null
  organization: string | null
  plan: string | null
}

/** The Codex worker's ChatGPT sign-in (`auth::status`). */
export interface CodexSignIn {
  accountId: string
  email: string | null
  plan: string | null
}

/** `pro` → `Pro`, `max_20x` → `Max 20x`. */
function planName(plan: string): string {
  return plan
    .split(/[_\s-]+/)
    .filter(Boolean)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(' ')
}

/** `ChatGPT Pro account`, `Claude Max account`; the bare kind without a plan. */
export function signInMethod(
  product: string,
  plan: string | null | undefined,
): string {
  return plan ? `${product} ${planName(plan)} account` : `${product} account`
}

export type ProviderAccounts = ReadonlyMap<string, ProviderAccount>

const EMPTY: ProviderAccounts = new Map()

const ProviderAccountsContext = createContext<ProviderAccounts | null>(null)

export function ProviderAccountsProvider({
  value,
  children,
}: {
  value: ProviderAccounts
  children: ReactNode
}) {
  return (
    <ProviderAccountsContext.Provider value={value}>
      {children}
    </ProviderAccountsContext.Provider>
  )
}

/** The accounts a parent provided, or null outside a provider. */
export function useScopedProviderAccounts(): ProviderAccounts | null {
  return useContext(ProviderAccountsContext)
}

/** The accounts in scope; an empty map outside a provider. */
export function useProviderAccounts(): ProviderAccounts {
  return useContext(ProviderAccountsContext) ?? EMPTY
}

export function accountOf(
  accounts: ProviderAccounts,
  providerId: string | null | undefined,
): ProviderAccount | null {
  return providerId ? (accounts.get(providerId) ?? null) : null
}

/** A ChatGPT account id is a UUID: its start tells two apart. */
export function shortAccountId(id: string): string {
  return id.length > 12 ? `${id.slice(0, 8)}…` : id
}

interface ClaudeAccountRef {
  id: string
  name: string
  color: string
  email: string | null
  plan?: string | null
}

/**
 * The map a surface shows: the Claude Code account it resolved (the chat's,
 * or the global one), plus the Codex sign-in and the API keys read here.
 */
export function buildProviderAccounts(input: {
  claude: { account: ClaudeAccountRef | null; count: number }
  codex: CodexSignIn | null
  keyHints: ReadonlyMap<string, string>
  /** Claude Code's own sign-in: the account when no accounts worker
   *  names one, and the organization either way. */
  claudeSignIn?: ClaudeSignIn | null
  copilot?: CopilotSignIn | null
  antigravity?: AntigravitySignIn | null
}): ProviderAccounts {
  const map = new Map<string, ProviderAccount>()
  const claude = input.claude.account
  if (claude) {
    map.set('claude-code', {
      label: claude.name,
      title: `Claude Code account ${claude.name}`,
      color: claude.color,
      multiple: input.claude.count > 1,
      id: claude.id,
      email: claude.email ?? undefined,
      method: signInMethod('Claude', claude.plan),
    })
  } else if (input.claudeSignIn) {
    const own = input.claudeSignIn
    map.set('claude-code', {
      label: own.email ?? 'Claude account',
      personal: own.email ? 'email' : undefined,
      title: 'Claude Code account',
      multiple: false,
      email: own.email ?? undefined,
      organization: own.organization ?? undefined,
      method: signInMethod('Claude', own.plan),
    })
  }
  const codex = input.codex
  if (codex) {
    map.set('openai-codex', {
      label: codex.email ?? shortAccountId(codex.accountId),
      personal: codex.email ? 'email' : 'account ID',
      title: 'ChatGPT account',
      multiple: false,
      detail: codex.accountId,
      email: codex.email ?? undefined,
      method: signInMethod('ChatGPT', codex.plan),
    })
  }
  const copilot = input.copilot
  if (copilot) {
    const who = copilot.login ?? copilot.email
    map.set('github-copilot', {
      label: who ?? 'GitHub account',
      personal: copilot.login ? 'username' : who ? 'email' : undefined,
      title: 'GitHub account',
      multiple: false,
      email: copilot.email ?? undefined,
      username: copilot.login ?? undefined,
      method: signInMethod('Copilot', copilot.plan),
    })
  }
  const agy = input.antigravity
  if (agy) {
    const method = ANTIGRAVITY_METHOD[agy.method]
    const kind: ConnectionKind | undefined =
      agy.method === 'gemini-key' ? 'api' : undefined
    map.set('antigravity', {
      label: method,
      title: `Antigravity, ${method}`,
      multiple: false,
      method,
      kind,
    })
  }
  for (const [providerId, hint] of input.keyHints) {
    map.set(providerId, {
      label: hint,
      title: `API key ${hint}`,
      multiple: false,
      method: 'API key',
    })
  }
  return map
}

/* The sign-ins and the key hints change rarely: one read per page, again
   after a minute, shared by every surface. */
const READ_TTL_MS = 60_000
const signInReads = new Map<string, { at: number; value: Promise<unknown> }>()
const keyReads = new Map<
  string,
  { at: number; value: Promise<string | null> }
>()

function fresh(at: number): boolean {
  return Date.now() - at < READ_TTL_MS
}

/** One provider function's answer, kept for a minute; null when it fails
 *  (an older worker without the function, a provider that is down). */
function readCached<T>(
  fn: string,
  parse: (answer: unknown) => T | null,
): Promise<T | null> {
  const kept = signInReads.get(fn)
  if (kept && fresh(kept.at)) return kept.value as Promise<T | null>
  const value = (async () => {
    try {
      const client = await getIiiClient()
      return parse(await client.call(fn, {}, { timeoutMs: 8_000 }))
    } catch {
      return null
    }
  })()
  signInReads.set(fn, { at: Date.now(), value })
  return value
}

const text = (value: unknown): string | null =>
  typeof value === 'string' && value.trim() ? value.trim() : null

export function parseCodexStatus(answer: unknown): CodexSignIn | null {
  const status = answer as Record<string, unknown> | null
  const accountId = text(status?.account_id)
  return status?.status === 'authenticated' && accountId
    ? { accountId, email: text(status.email), plan: text(status.plan) }
    : null
}

export function parseClaudeStatus(answer: unknown): ClaudeSignIn | null {
  const status = answer as Record<string, unknown> | null
  return status?.signed_in === true
    ? {
        email: text(status.email),
        organization: text(status.organization),
        plan: text(status.plan),
      }
    : null
}

export function parseCopilotStatus(answer: unknown): CopilotSignIn | null {
  const status = answer as Record<string, unknown> | null
  return status?.signed_in === true
    ? {
        login: text(status.login),
        email: text(status.email),
        plan: text(status.plan),
      }
    : null
}

/** agy's status: how it signed in, from the credentials it found (a key or
 *  ADC only count when set up); a Google sign-in only once agy proved it
 *  (`signed_in: true`). An unknown sign-in names none. */
export function parseAntigravityStatus(
  answer: unknown,
): AntigravitySignIn | null {
  const status = answer as {
    signed_in?: unknown
    credentials?: { api_key?: unknown; adc?: unknown } | null
  } | null
  if (!status || status.signed_in === false) return null
  if (status.credentials?.api_key === true) return { method: 'gemini-key' }
  if (status.credentials?.adc === true) return { method: 'adc' }
  return status.signed_in === true ? { method: 'google' } : null
}

const SIGN_IN = {
  codex: ['provider::openai-codex::auth::status', parseCodexStatus],
  claude: ['provider::claude-code::auth::status', parseClaudeStatus],
  copilot: ['provider::github-copilot::auth::status', parseCopilotStatus],
  antigravity: ['provider::antigravity::status', parseAntigravityStatus],
} as const

function readKeyHint(secretName: string): Promise<string | null> {
  const kept = keyReads.get(secretName)
  if (kept && fresh(kept.at)) return kept.value
  const value = getSecret(secretName)
    .then((meta) => meta?.hint || null)
    .catch(() => null)
  keyReads.set(secretName, { at: Date.now(), value })
  return value
}

/** Forget the reads (tests; a sign-in or a new key on this page). */
export function resetProviderAccountReads(): void {
  signInReads.clear()
  keyReads.clear()
}

/** A provider's sign-in while it is present and answering; null otherwise. */
/**
 * A count that goes up once a read has gone stale (every minute while the
 * page is visible) and when the page comes back: the reads below run again
 * on it, so a switched account, a replaced key or a failed read is picked
 * up by surfaces already on screen.
 */
function useReadTick(): number {
  const [tick, setTick] = useState(0)
  useEffect(() => {
    const bump = () => {
      if (document.visibilityState === 'visible') setTick((n) => n + 1)
    }
    const timer = setInterval(bump, READ_TTL_MS)
    document.addEventListener('visibilitychange', bump)
    return () => {
      clearInterval(timer)
      document.removeEventListener('visibilitychange', bump)
    }
  }, [])
  return tick
}

function useSignIn<T>(
  present: boolean,
  fn: string,
  parse: (answer: unknown) => T | null,
  tick: number,
): T | null {
  const [signIn, setSignIn] = useState<T | null>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: `parse` is a module constant for each `fn`; `tick` re-reads a stale answer
  useEffect(() => {
    if (!present) {
      setSignIn(null)
      return
    }
    let cancelled = false
    void readCached(fn, parse).then((next) => {
      if (!cancelled) setSignIn(next)
    })
    return () => {
      cancelled = true
    }
  }, [present, fn, tick])
  return signIn
}

/**
 * The subscription providers' sign-ins and the stored keys' hints for the
 * providers present: shared reads, re-run once they go stale. Absent
 * providers are never asked.
 */
export function useConnectedAccounts(providers: readonly ProviderListEntry[]): {
  codex: CodexSignIn | null
  keyHints: ReadonlyMap<string, string>
  claudeSignIn: ClaudeSignIn | null
  copilot: CopilotSignIn | null
  antigravity: AntigravitySignIn | null
} {
  const present = (id: string) =>
    providers.some((p) => p.id === id && p.available !== false)
  const tick = useReadTick()
  const codex = useSignIn(present('openai-codex'), ...SIGN_IN.codex, tick)
  const claudeSignIn = useSignIn(
    present('claude-code'),
    ...SIGN_IN.claude,
    tick,
  )
  const copilot = useSignIn(present('github-copilot'), ...SIGN_IN.copilot, tick)
  const antigravity = useSignIn(
    present('antigravity'),
    ...SIGN_IN.antigravity,
    tick,
  )
  const [keyHints, setKeyHints] = useState<ReadonlyMap<string, string>>(
    () => new Map(),
  )
  const keyed = providers
    .filter(
      (p) =>
        connectionKindOf(p.id, p) === 'api' &&
        p.credential_source === 'secret' &&
        p.credential_ref,
    )
    .map((p) => [p.id, secretRefName(p.credential_ref)] as const)
    .filter((entry): entry is readonly [string, string] => Boolean(entry[1]))
  const keyedSig = keyed.map(([id, name]) => `${id}=${name}`).join(',')

  // biome-ignore lint/correctness/useExhaustiveDependencies: `keyedSig` is `keyed` as a stable key; `tick` re-reads a stale hint
  useEffect(() => {
    if (keyed.length === 0) {
      setKeyHints(new Map())
      return
    }
    let cancelled = false
    void Promise.all(
      keyed.map(async ([id, name]) => [id, await readKeyHint(name)] as const),
    ).then((pairs) => {
      if (cancelled) return
      setKeyHints(
        new Map(
          pairs.filter((pair): pair is readonly [string, string] =>
            Boolean(pair[1]),
          ),
        ),
      )
    })
    return () => {
      cancelled = true
    }
  }, [keyedSig, tick])

  return { codex, keyHints, claudeSignIn, copilot, antigravity }
}
